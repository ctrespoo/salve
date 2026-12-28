use super::*;

enum Delayed {
    Commit(RequestId, Command, RoomId, Arc<Message>),
    Request(RequestId, Command),
    Confirm(RequestId),
    Sync(RoomId),
    Microphone(RoomId),
    Delivery(RoomId, MessageId, u8),
    Channels(RoomId, DefaultChannels),
}
enum Lookup<'a> {
    Pins,
    Saved(&'a [EventId]),
    Text(&'a str),
    Shared(SharedFilter),
}
pub struct Demo {
    queue: RefCell<Vec<(Instant, Delayed)>>,
    rejected: Cell<bool>,
    tx: UnboundedSender<Event>,
    media: Rc<Frames>,
    rooms: RefCell<Vec<Arc<Room>>>,
    spaces: RefCell<Vec<Arc<Community>>>,
    messages: RefCell<HashMap<RoomId, Vec<TimelineItem>>>,
    call: RefCell<Option<Call>>,
    account: RefCell<Account>,
    style: RefCell<ProfileStyle>,
    keywords: RefCell<Vec<AlertWord>>,
    contacts: RefCell<Vec<UserId>>,
    directory: RefCell<HashMap<RoomId, RoomDirectory>>,
    stickers: RefCell<HashMap<MediaId, Arc<[u8]>>>,
    members: RefCell<Vec<Member>>,
    devices: RefCell<MediaDevices>,
    serial: Cell<u64>,
    failed: RefCell<HashSet<&'static str>>,
    ignored: RefCell<Vec<Person>>,
    security: RefCell<Security>,
    muted_by_deafen: Cell<bool>,
    past: RefCell<Option<RoomId>>,
}
fn older_page() -> Vec<TimelineItem> {
    [
        "Tudo pronto pro treino?",
        "Quase! Vou buscar o controle.",
        "Temos até as oito.",
        "Já volto!",
        "A pista já abriu?",
        "Já! A largada é na orla.",
        "Qual é a primeira curva?",
        "Treino de sábado · Curva do Sol",
        "Vou testar o carro novo.",
        "Avisa quando entrar!",
        "Já estou na sala.",
        "Bom treino!",
        "Nos vemos na pista.",
        "Vou chamar a Yumi.",
        "Entrei também.",
        "Bora!",
    ]
    .into_iter()
    .enumerate()
    .map(|(i, text)| {
        let mut m = message(if i % 2 == 0 { 4 } else { 0 }, 470 - i as i64 * 10, sample(text));
        if i == 7 {
            m.event = Some(EventId::new("old"))
        }
        TimelineItem::Message(Arc::new(m))
    })
    .collect()
}
impl Demo {
    pub fn new(tx: UnboundedSender<Event>) -> Self {
        Self {
            tx,
            queue: RefCell::default(),
            rejected: Cell::default(),
            media: Rc::new(Frames::new()),
            rooms: RefCell::new(rooms()),
            spaces: RefCell::new(communities()),
            messages: RefCell::default(),
            call: RefCell::default(),
            account: RefCell::new(account()),
            style: RefCell::default(),
            keywords: RefCell::default(),
            contacts: RefCell::default(),
            directory: RefCell::default(),
            stickers: RefCell::default(),
            members: RefCell::new(members().to_vec()),
            devices: RefCell::new(MediaDevices {
                speakers: Arc::from([
                    MediaDevice { id: MediaDeviceId::new("fonte-1"), name: "Headset".into() },
                    MediaDevice { id: MediaDeviceId::new("fonte-2"), name: "Monitor".into() },
                ]),
                speaker: flag("output").then(|| MediaDeviceId::new("fonte-1")),
                microphones: Arc::from([MediaDevice { id: MediaDeviceId::new("1"), name: "Headset".into() }]),
                ..Default::default()
            }),
            serial: Cell::new(0),
            failed: RefCell::default(),
            ignored: RefCell::default(),
            security: RefCell::new(security()),
            muted_by_deafen: Cell::new(false),
            past: RefCell::default(),
        }
    }
    pub fn animate(&self, n: usize) {
        if n == 5
            && flag("disconnect")
            && let Some(c) = self.call.take()
        {
            self.publish_call();
            self.emit(Event::CallFailed {
                room: c.room,
                failure: Failure::new(FailureKind::ConnectionLost, "demo"),
            });
        }
        if n == 6 && (flag("publish") || flag("resume") || flag("lose")) {
            self.change_call(|c| {
                c.phase = CallPhase::Connected;
                if flag("lose") {
                    c.share = ShareState::Off;
                    c.problem = Some(Failure::new(FailureKind::ShareLost, "demo"));
                } else {
                    c.share = ShareState::On {
                        title: Some("Curva do Sol".into()),
                        preview: Some(TrackId::new("race")),
                        audio: ShareAudio::None,
                    };
                }
            });
        }
        if flag("network-drop") && n == 5 {
            self.emit(Event::Connection(Connection::Offline))
        }
        if flag("network-return") && n == 5 || flag("network-drop") && n == 9 {
            self.emit(Event::Connection(Connection::Online))
        }
        if flag("reconnect") && matches!(n, 4..=7) {
            self.change_call(|c| {
                c.phase = match n {
                    7 => CallPhase::Connected,
                    5 => CallPhase::Connecting,
                    _ => CallPhase::Reconnecting,
                };
                Arc::make_mut(&mut c.participants)[0].microphone = Some(n == 7);
            })
        }
        if flag("thumbnails") && self.call.borrow().is_some() {
            let _ = self.handle(Command::RefreshShareSources);
        }
        if n == 3
            && (flag("declined") || flag("timed-out"))
            && let Some(c) = self.call.take()
        {
            self.publish_call();
            self.history(c.room.clone(), |items| items.push(TimelineItem::NewMessages));
            self.emit(Event::CallNotAnswered {
                room: c.room,
                reason: if flag("declined") { NotAnswered::Declined } else { NotAnswered::TimedOut },
            });
        }
        if n == 6 && flag("answered") {
            self.change_call(|c| {
                c.phase = CallPhase::Connected;
                c.participants = call(c.room.clone()).participants[..2].into();
                Arc::make_mut(&mut c.participants)[1].share = None;
            });
        }
        if n == 3 && flag("end") {
            self.change_call(|call| {
                call.watching = None;
                for v in Arc::make_mut(&mut call.participants) {
                    v.share = None;
                }
            });
        }
    }
    fn emit(&self, e: Event) {
        let _ = self.tx.unbounded_send(e);
    }
    /// True the first time only, so an enabled failure scenario fails once.
    fn once(&self, scenario: &'static str) -> bool {
        flag(scenario) && self.failed.borrow_mut().insert(scenario)
    }
    fn joined(&self) {
        self.emit(Event::Session(SessionState::SignedIn(self.account.borrow().clone())));
        self.emit(Event::OwnPresence(OwnPresence {
            mode: Availability::Online,
            observed: Presence::Online,
            status: None,
        }));
        self.emit(Event::Connection(if flag("offline") || flag("network-return") {
            Connection::Offline
        } else if flag("loading") {
            Connection::Syncing
        } else {
            Connection::Online
        }));
        self.emit(Event::Security(self.security.borrow().clone()));
        if !flag("empty") && !flag("loading") {
            self.refresh_rooms();
            if flag("typing") {
                for (name, people) in [
                    ("Bia Santos", vec![user(0)]),
                    ("Turma da laje", vec![user(3), user(5)]),
                    ("Café das seis", vec![user(2), user(1), user(3)]),
                ] {
                    self.emit(Event::Typing { room: RoomId::new(name), people: people.into() });
                }
            }
        }
    }
    pub fn boot(&self) {
        if flag("restoring") {
            self.emit(Event::Session(SessionState::Restoring));
            return;
        }
        if flag("session") {
            self.emit(Event::Session(SessionState::SignedOut {
                reason: Some(Failure::new(FailureKind::Storage, "demo")),
            }));
            return;
        }
        if flag("login") || flag("browser") {
            self.emit(Event::Session(SessionState::SignedOut { reason: None }));
            if flag("browser") {
                self.browser()
            }
            return;
        }
        self.joined();
        if ["watch", "call", "sharing", "share-failure", "declined", "timed-out", "no-video", "answered"]
            .into_iter()
            .any(flag)
        {
            let _ = self.handle(Command::JoinCall {
                room: RoomId::new("Jogando agora"),
                ring: false,
                microphone: true,
                camera: false,
            });
        }
        if flag("incoming") {
            self.emit(Event::IncomingCall(Some(IncomingCall {
                room: RoomId::new(if flag("group") { "Café das seis" } else { "Bia Santos" }),
                from: user(0),
                video: false,
            })))
        }
        if flag("emojis") {
            let values = [
                ("🐙", "Octopus"),
                ("☁️", "Cloud"),
                ("🍓", "Strawberry"),
                ("🌙", "Moon"),
                ("🔑", "Key"),
                ("🚀", "Rocket"),
                ("🐢", "Turtle"),
            ];
            self.verify(VerificationStep::Compare(VerificationCode::Emoji(
                values.into_iter().map(|(symbol, name)| (symbol.into(), name.into())).collect(),
            )))
        }
        if flag("verify") {
            self.verify(VerificationStep::Compare(VerificationCode::Numbers([4921, 7035, 1852])))
        }
    }
    fn browser(&self) {
        self.emit(Event::Session(SessionState::WaitingBrowser { url: "https://example.invalid/".into() }))
    }
    fn refresh_rooms(&self) {
        self.emit(Event::Communities(self.spaces.borrow().clone().into()));
        self.emit(Event::Rooms(self.rooms.borrow().clone().into()))
    }
    fn verify(&self, step: VerificationStep) {
        self.emit(Event::Verification(Some(Verification {
            id: VerificationId::new("demo"),
            user: user(4).id,
            device_name: Some("Notebook".into()),
            own_device: true,
            step,
        })))
    }
    fn initial_channels(&self, community: &RoomId, labels: &DefaultChannels) -> Arc<[Category]> {
        let mut channels = Vec::new();
        for (name, kind, room_kind) in [
            (labels.general.as_ref(), ChannelKind::Text, RoomKind::Text),
            (labels.announcements.as_ref(), ChannelKind::Announcements, RoomKind::Announcements),
            (labels.voice.as_ref(), ChannelKind::Voice, RoomKind::Voice),
        ] {
            if flag("partial") && kind != ChannelKind::Voice {
                continue;
            }
            let mut r = room(name, room_kind);
            r.name = name.into();
            r.id = RoomId::new(format!("{}/{name}", community.as_str()));
            r.member_count = 1;
            r.active_ms = NOW;
            self.messages.borrow_mut().insert(
                r.id.clone(),
                vec![TimelineItem::Notice {
                    id: MessageId::new("created"),
                    who: user(4),
                    notice: Notice::Created,
                    timestamp_ms: NOW,
                }],
            );
            channels.push(Channel {
                id: r.id.clone(),
                name: name.into(),
                kind,
                access: ChannelAccess::Joined,
                restricted: false,
            });
            self.rooms.borrow_mut().push(Arc::new(r));
        }
        Arc::from([Category { id: None, name: "".into(), channels: channels.into() }])
    }
    /// Unlike `room`, never reuses the ID of an existing room with the same name.
    fn new_room_id(&self, prefix: &str) -> RoomId {
        // Timelines are never removed, so their count only grows with each created room.
        RoomId::new(format!("{prefix}/{}", self.messages.borrow().len()))
    }
    fn publish_call(&self) {
        self.emit(Event::Call(self.call.borrow().clone().map(Arc::new)))
    }
    fn change_call(&self, f: impl FnOnce(&mut Call)) {
        if let Some(c) = self.call.borrow_mut().as_mut() {
            f(c)
        }
        self.publish_call()
    }
    fn history(&self, id: RoomId, edit: impl FnOnce(&mut Vec<TimelineItem>)) {
        let mut map = self.messages.borrow_mut();
        let items = map.entry(id.clone()).or_insert_with(|| timeline(&id));
        if self.past.borrow().as_ref() == Some(&id) {
            self.past.replace(None);
            for item in items.iter_mut() {
                if let TimelineItem::Message(m) = item {
                    let m = Arc::make_mut(m);
                    m.id = MessageId::new(format!("live-{}", m.id.as_str()))
                }
            }
        }
        edit(items);
        self.emit(Event::Timeline(Arc::new(Timeline {
            focus: None,
            newer: History::Complete,
            room: id,
            history: if flag("paginate") && items.len() < 16 { History::Idle } else { History::Complete },
            items: items.clone().into(),
        })))
    }
    fn thread(&self, id: ThreadId) {
        let messages = self.messages.borrow();
        let items = messages
            .get(&id.room)
            .into_iter()
            .flatten()
            .filter(|item| {
                matches!(item,TimelineItem::Message(m) if m.event.as_ref() == Some(&id.root)
                || matches!(&m.thread, Some(ThreadRelation::Reply {root}) if root == &id.root))
            })
            .cloned()
            .collect();
        self.emit(Event::Thread {
            root: id.root,
            timeline: Arc::new(Timeline {
                room: id.room,
                focus: None,
                history: History::Complete,
                newer: History::Complete,
                items,
            }),
        });
    }

    fn caption(v: &mut Media, text: Option<Arc<str>>) {
        v.spoiler_source = None;
        v.caption = text.filter(|value| !value.is_empty()).map(|text| match spoiler::display(&text, false) {
            std::borrow::Cow::Borrowed(_) => text,
            std::borrow::Cow::Owned(preview) => {
                v.spoiler_source = Some(text);
                preview.into()
            }
        });
    }
    fn chat_text(text: Arc<str>) -> Body {
        match spoiler::display(&text, false) {
            std::borrow::Cow::Borrowed(_) => Body::Text(text),
            std::borrow::Cow::Owned(preview) => Body::Spoiler { preview: preview.into(), source: text },
        }
    }

    fn edit_body(body: &mut Body, text: Arc<str>) {
        match body {
            Body::Image(v) | Body::Video(v) | Body::File(v) => Self::caption(v, Some(text)),
            _ => *body = Self::chat_text(text),
        }
    }

    fn preview(body: &Body) -> PreviewContent {
        match body {
            Body::Text(s) | Body::Spoiler { preview: s, .. } => PreviewContent::Text(s.clone()),
            Body::Poll(poll) => PreviewContent::Text(format!("📊 {}", poll.question).into()),
            Body::Voice { media, .. } => {
                PreviewContent::Voice { duration_ms: media.duration_ms.unwrap_or_default() }
            }
            Body::Image(_) => PreviewContent::Image,
            Body::Location(_) => PreviewContent::Location,
            Body::Sticker(_) => PreviewContent::Sticker,
            Body::Video(_) => PreviewContent::Video,
            Body::File(v) => PreviewContent::File(v.file_name.clone()),
            Body::Deleted => PreviewContent::Deleted,
            _ => PreviewContent::Other,
        }
    }
    fn post(&self, id: RoomId, body: Body, reply_to: Option<EventId>) {
        self.post_message(id, body, reply_to, false)
    }

    fn post_message(&self, id: RoomId, body: Body, reply_to: Option<EventId>, emote: bool) {
        self.serial.set(self.serial.get() + 1);
        if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|r| r.id == id) {
            let content = Self::preview(&body);
            Arc::make_mut(r).latest = Some(Preview {
                event: None,
                receipt: None,
                pending: flag("slow")
                    || flag("offline")
                    || flag("server")
                    || (flag("send-failure") && self.serial.get() == 1),
                sender: Some(user(4)),
                mine: true,
                content,
                timestamp_ms: NOW,
            });
        }
        self.refresh_rooms();
        self.history(id.clone(), |items| {
            let mut m = message(4, 0, "");
            m.id = MessageId::new(format!("post{}", self.serial.get()));
            m.event = Some(EventId::new(m.id.as_str()));
            m.can_edit = matches!(
                body,
                Body::Text(_) | Body::Spoiler { .. } | Body::Image(_) | Body::Video(_) | Body::File(_)
            );
            m.body = body;
            m.emote = emote;
            if id.as_str() == "notes" {
                m.delivery = Delivery::Sent;
                m.read_by = Arc::default();
            }
            m.reply_to = reply_to.map(|id| Reply {
                id: MessageId::new(id.as_str()),
                event: id,
                sender: None,
                preview: None,
            });
            if flag("offline") || flag("server") {
                m.event = None;
                m.delivery = Delivery::Queued
            } else if flag("send-failure") && self.serial.get() == 1 {
                m.event = None;
                m.delivery = Delivery::Failed(Failure::new(FailureKind::ServerUnavailable, "demo"));
                self.delay(11000, Delayed::Delivery(id.clone(), m.id.clone(), 5));
            }
            if flag("slow") && !matches!(m.delivery, Delivery::Queued | Delivery::Failed(_)) {
                m.event = None;
                m.delivery = Delivery::Sending { progress_percent: None };
                let last = if id.as_str() == "notes" { 5 } else { 6 };
                for n in 1..=last {
                    self.delay(700 * u64::from(n), Delayed::Delivery(id.clone(), m.id.clone(), n));
                }
            }
            items.push(TimelineItem::Message(Arc::new(m)));
        })
    }
    fn edit(&self, room: RoomId, id: MessageId, f: impl FnOnce(&mut Message)) {
        self.history(room, |items| {
            for item in items {
                if let TimelineItem::Message(m) = item
                    && m.id == id
                {
                    f(Arc::make_mut(m));
                    break;
                }
            }
        })
    }
    fn members(&self, room: RoomId) {
        self.emit(Event::Members { room, members: self.members.borrow().clone().into() })
    }
    fn results(&self, id: RoomId, lookup: Lookup<'_>) -> Outcome {
        let mut items = Vec::new();
        if let Some(list) = self.messages.borrow().get(&id) {
            for v in list.iter().rev() {
                if let TimelineItem::Message(m) = v
                    && let Some(event) = &m.event
                    && match lookup {
                        Lookup::Text(q) => {
                            matches!(&m.body,Body::Text(text) | Body::Spoiler {preview: text,..} if text.to_lowercase().contains(&q.to_lowercase()))
                        }
                        Lookup::Saved(saved) => saved.contains(event),
                        Lookup::Pins => m.pinned,
                        Lookup::Shared(filter) => match filter {
                            SharedFilter::PhotosAndVideos => {
                                matches!(m.body, Body::Image(_) | Body::Video(_))
                            }
                            SharedFilter::Voice => matches!(m.body, Body::Voice { .. }),
                            SharedFilter::Files => matches!(m.body, Body::File(_)),
                            SharedFilter::Links => matches!(&m.body,Body::Text(text) if text.contains("://")),
                        },
                    }
                {
                    let attachment = match &m.body {
                        Body::Image(v) | Body::Video(v) | Body::File(v) | Body::Voice { media: v, .. }
                            if matches!(lookup, Lookup::Shared(_)) =>
                        {
                            Some(Arc::new(v.clone()))
                        }
                        _ => None,
                    };
                    items.push(FoundMessage {
                        attachment,
                        sender: m.sender.clone(),
                        timestamp_ms: m.timestamp_ms,
                        event: event.clone(),
                        content: Self::preview(&m.body),
                    })
                }
            }
        }
        if let Lookup::Saved(saved) = lookup {
            items.sort_by_key(|m| saved.iter().position(|id| id == &m.event));
        }
        let practice = sample("Treino de sábado · Curva do Sol");
        if let Lookup::Text(q) = lookup
            && !items.iter().any(|item| item.event.as_str() == "old")
            && (practice.to_lowercase().contains(&q.to_lowercase())
                || (!flag("en") && q.to_lowercase() == "sabado"))
        {
            items.push(FoundMessage {
                attachment: None,
                sender: user(0),
                timestamp_ms: NOW - 24000000,
                event: EventId::new("old"),
                content: PreviewContent::Text(practice.into()),
            })
        }
        Outcome::Messages(FoundMessages { items: items.into(), next: None })
    }
    fn handle(&self, cmd: Command) -> Result<Outcome, Failure> {
        use Command::*;
        match cmd {
            SetDeafened(b) => self.change_call(|c| {
                if b && !c.deafened {
                    self.muted_by_deafen.set(c.microphone);
                    c.microphone = false
                }
                if !b && self.muted_by_deafen.replace(false) {
                    c.microphone = true
                }
                c.deafened = b;
                Arc::make_mut(&mut c.participants)[0].microphone = Some(c.microphone);
            }),
            SetPresence { mode, status } => {
                self.emit(Event::OwnPresence(OwnPresence { mode, observed: mode.requested(), status }))
            }
            LoadProfileStyle => return Ok(Outcome::ProfileStyle(Some(self.style.borrow().clone()))),
            SetProfileStyle(next) => {
                self.style.replace(next.clone());
                return Ok(Outcome::ProfileStyle(Some(next)));
            }
            LoadProfile(id) => {
                if let Some(m) = self.members.borrow().iter().find(|m| m.person.id == id) {
                    return Ok(Outcome::Profile(Profile {
                        person: m.person.clone(),
                        style: if self.account.borrow().user_id == id {
                            self.style.borrow().clone()
                        } else {
                            ProfileStyle {
                                cover: ProfileCover::Ocean,
                                bio: sample("Café, praia e corrida de sábado. 🏁").into(),
                            }
                        },
                        presence: m.presence,
                        status: None,
                        verified: false,
                        ignored: false,
                        shared_rooms: self.rooms.borrow().iter().take(3).map(|r| r.id.clone()).collect(),
                    }));
                }
            }
            SetContact { user, saved } => {
                let users = {
                    let mut users = self.contacts.borrow_mut();
                    users.retain(|id| id != &user);
                    if saved {
                        users.push(user);
                        users.sort_unstable_by(|a, b| a.as_str().cmp(b.as_str()));
                    }
                    Arc::from(users.as_slice())
                };
                self.emit(Event::Contacts(users));
            }
            SetIgnored { user, ignored } => {
                let people = {
                    let mut people = self.ignored.borrow_mut();
                    people.retain(|p| p.id != user);
                    if ignored {
                        let members = self.members.borrow();
                        people.extend(members.iter().find(|m| m.person.id == user).map(|m| m.person.clone()));
                    }
                    Arc::from(people.as_slice())
                };
                self.emit(Event::Ignored(people));
            }
            MakeMessageLink { room, event } => {
                return Ok(Outcome::Link(format!("https://matrix.to/#/{room}/{event}").into()));
            }
            Report { .. } => {}
            Forward { from, to, messages } => {
                let bodies: Vec<_> = self
                    .messages
                    .borrow()
                    .get(&from)
                    .into_iter()
                    .flatten()
                    .filter_map(|i| match i {
                        TimelineItem::Message(m) if messages.contains(&m.id) => Some(m.body.clone()),
                        _ => None,
                    })
                    .collect();
                for target in to {
                    for body in &bodies {
                        self.post(target.clone(), body.clone(), None)
                    }
                }
            }
            FocusLatest(id) => self.history(id, |_| {}),
            LoadNewer(id) => self.history(id, |v| {
                if flag("anchor") {
                    let mut page = older_page();
                    for item in &mut page {
                        if let TimelineItem::Message(m) = item {
                            let m = Arc::make_mut(m);
                            m.id = MessageId::new(format!("live-{}", m.id.as_str()))
                        }
                    }
                    v.splice(0..0, page);
                }
            }),
            FocusMessage { room, event } => {
                if self.messages.borrow().get(&room).is_some_and(|v| {
                    v.iter().any(|i| matches!(i,TimelineItem::Message(m) if m.event.as_ref()==Some(&event)))
                }) {
                    return Ok(Outcome::Done);
                }
                self.past.replace(Some(room.clone()));
                let mut m = message(0, 400, sample("Treino de sábado · Curva do Sol"));
                m.event = Some(event.clone());
                self.emit(Event::Timeline(Arc::new(Timeline {
                    room,
                    focus: Some(event),
                    history: History::Complete,
                    newer: History::Idle,
                    items: if flag("anchor") {
                        older_page().into()
                    } else {
                        Arc::from([TimelineItem::Message(Arc::new(m))])
                    },
                })))
            }
            SetPinned { room, event, pinned } => self.history(room, |items| {
                for i in items {
                    if let TimelineItem::Message(m) = i
                        && m.event.as_ref() == Some(&event)
                    {
                        Arc::make_mut(m).pinned = pinned
                    }
                }
            }),
            FindMessages(FindRequest::Start { rooms, text, source }) => {
                let all = self.rooms.borrow();
                let mut items = Vec::new();
                let term = text.to_lowercase();
                for id in rooms.iter() {
                    let Some(room) = all.iter().find(|r| r.id == *id) else { continue };
                    let mut messages = self.messages.borrow_mut();
                    let list = messages.entry(id.clone()).or_insert_with(|| timeline(id));
                    for item in list.iter().rev() {
                        let TimelineItem::Message(m) = item else { continue };
                        let Some(event) = &m.event else { continue };
                        if source == SearchSource::Bookmarks && !room.bookmarks.contains(event) {
                            continue;
                        }
                        let content = Self::preview(&m.body);
                        if term.is_empty()
                            || matches!(&content,PreviewContent::Text(text) | PreviewContent::File(text) if text.to_lowercase().contains(&term))
                        {
                            items.push(MessageMatch {
                                room: id.clone(),
                                message: FoundMessage {
                                    sender: m.sender.clone(),
                                    event: event.clone(),
                                    timestamp_ms: m.timestamp_ms,
                                    content,
                                    attachment: None,
                                },
                            });
                        }
                    }
                }
                return Ok(Outcome::Matches(MatchPage {
                    items,
                    checked: rooms.len(),
                    total: rooms.len(),
                    unavailable: 0,
                    next: None,
                }));
            }
            FindMessages(FindRequest::Close | FindRequest::Next(_)) => {}
            SearchMessages { from: None, .. } if flag("snippets") => {
                return Ok(Outcome::Messages(FoundMessages {
                    items: Arc::default(),
                    next: Some("mais".into()),
                }));
            }
            SearchMessages { room, query, .. } => return Ok(self.results(room, Lookup::Text(&query))),
            FindByDate { room, timestamp_ms } => {
                let messages = self.messages.borrow();
                let id = messages.get(&room).and_then(|items| {
                    items.iter().find_map(|item| {
                        let TimelineItem::Message(message) = item else { return None };
                        if u64::try_from(message.timestamp_ms).ok()? < timestamp_ms
                            || message.body == Body::Deleted
                        {
                            return None;
                        }
                        message.event.clone()
                    })
                });
                return Ok(Outcome::MessageAt(id));
            }
            LoadPinned(id) => return Ok(self.results(id, Lookup::Pins)),
            BrowseShared { room, filter, .. } => return Ok(self.results(room, Lookup::Shared(filter))),
            LoadBookmarks { room, .. } => {
                let rooms = self.rooms.borrow();
                let saved = rooms.iter().find(|v| v.id == room).map_or(&[][..], |r| r.bookmarks.as_ref());
                return Ok(self.results(room, Lookup::Saved(saved)));
            }
            SetRoomAvatar { ref room, image } if self.spaces.borrow().iter().any(|v| v.id == *room) => {
                if let Some(c) = self.spaces.borrow_mut().iter_mut().find(|v| v.id == *room) {
                    Arc::make_mut(c).avatar = image.map(|_| MediaId::new("game"))
                }
                self.refresh_rooms()
            }
            EditChatList { list, add, remove } => {
                for room in self.rooms.borrow_mut().iter_mut() {
                    if add.contains(&room.id) || remove.contains(&room.id) {
                        let updated = Arc::make_mut(room);
                        let mut lists = updated.lists.to_vec();
                        lists.retain(|label| label != &list);
                        if add.contains(&updated.id) {
                            lists.push(list.clone());
                        }
                        updated.lists = lists.into();
                    }
                }
                self.refresh_rooms()
            }
            EnableEncryption(ref room)
            | SetRoomAvatar { ref room, .. }
            | SetHistoryAccess { ref room, .. }
            | SetArchived { ref room, .. }
            | SetChatPinned { ref room, .. }
            | SetBookmarks { ref room, .. }
            | SetFavourite { ref room, .. }
            | SetUnread { ref room, .. } => {
                if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|v| v.id == *room) {
                    let r = Arc::make_mut(r);
                    match cmd {
                        SetUnread { unread, .. } => {
                            r.marked_unread = unread;
                            r.unread = 0
                        }
                        SetFavourite { favourite, .. } => r.favourite = favourite,
                        SetBookmarks { events, saved, .. } => {
                            let mut list = r.bookmarks.to_vec();
                            list.retain(|existing| !events.contains(existing));
                            if saved {
                                list.splice(0..0, events);
                            }
                            r.bookmarks = list.into();
                        }
                        SetArchived { archived, .. } => r.archived = archived,
                        SetChatPinned { pinned, .. } => r.chat_pinned = pinned,
                        SetRoomAvatar { image, .. } => r.avatar = image.map(|_| MediaId::new("game")),
                        SetHistoryAccess { history, .. } => r.history = Some(history),
                        _ => r.encryption = Encryption::Encrypted,
                    }
                }
                self.refresh_rooms()
            }

            DiscoverProvider { server } => {
                return Ok(Outcome::Provider(Provider {
                    registration: if server.as_ref() == "matrix.org" {
                        Registration::Browser
                    } else {
                        Registration::Form { needs_token: false }
                    },
                    server,
                    password: true,
                    browser: true,
                }));
            }
            SignInWithBrowser { .. } => self.browser(),
            SignInWithPassword { .. } if flag("password") => {
                self.emit(Event::Session(SessionState::SignedOut {
                    reason: Some(Failure::new(FailureKind::WrongCredentials, "demo")),
                }))
            }
            SignInWithPassword { .. } | Register { .. } => self.joined(),
            CancelSignIn | SignOut => self.emit(Event::Session(SessionState::SignedOut { reason: None })),
            SetDisplayName(name) => {
                self.account.borrow_mut().display_name = name;
                self.emit(Event::Session(SessionState::SignedIn(self.account.borrow().clone())))
            }
            SetAvatar(v) => {
                self.account.borrow_mut().avatar = v.map(|_| MediaId::new("game"));
                self.emit(Event::Session(SessionState::SignedIn(self.account.borrow().clone())))
            }
            RefreshSecurity => (),
            SignOutDevice { device, password: None } => return Ok(Outcome::DevicePasswordRequired(device)),
            SignOutDevice { device, password: Some(_) } => {
                let mut s = self.security.borrow_mut();
                s.devices = s.devices.iter().filter(|d| d.id != device || d.current).cloned().collect();
                self.emit(Event::Security(s.clone()));
            }
            RenameDevice { device, name } => {
                let mut s = self.security.borrow_mut();
                if let Some(d) = Arc::make_mut(&mut s.devices).iter_mut().find(|v| v.id == device) {
                    d.name = name
                }
                self.emit(Event::Security(s.clone()))
            }
            StartVerification { .. } | AcceptVerification(_) => {
                self.verify(VerificationStep::Compare(VerificationCode::Numbers([4921, 7035, 1852])))
            }
            ConfirmVerification { matches, .. } => self.verify(if matches {
                VerificationStep::Done
            } else {
                VerificationStep::Cancelled(Failure::new(FailureKind::VerificationMismatch, "demo"))
            }),
            CancelVerification(_) => self.emit(Event::Verification(None)),
            EnableRecovery => return Ok(Outcome::RecoveryKey(Secret::new("DEMO 1234 5678 9012"))),
            Recover { .. } => {
                let mut s = self.security.borrow_mut();
                s.recovery = RecoveryState::Enabled;
                self.emit(Event::Security(s.clone()))
            }
            ManageDirectory { room, change } => {
                use DirectoryChange::*;
                let mut all = self.directory.borrow_mut();
                let item = all.entry(room).or_insert_with(|| RoomDirectory {
                    server: "salve.test".into(),
                    aliases: Some(Arc::default()),
                    ..Default::default()
                });
                match change {
                    Inspect => {}
                    SetListed(listed) => item.listed = listed,
                    CopyAlias(address) => return Ok(Outcome::Link(address)),
                    AddAlias(name) => {
                        let address: Arc<str> = format!("#{name}:salve.test").into();
                        let mut aliases = item.aliases.as_deref().unwrap_or_default().to_vec();
                        if name.as_ref() == "salve" || aliases.iter().any(|a| a.address == address) {
                            return Err(Failure::new(FailureKind::AliasTaken, "example"));
                        }
                        aliases.push(LocalAlias { address, alternate: false });
                        item.aliases = Some(aliases.into());
                    }
                    SetPrimary { address, primary } => item.primary = primary.then_some(address),
                    RemoveAlias(address) => {
                        item.aliases = Some(
                            item.aliases
                                .as_deref()
                                .unwrap_or_default()
                                .iter()
                                .filter(|a| a.address != address)
                                .cloned()
                                .collect(),
                        );
                    }
                }
                return Ok(Outcome::RoomDirectory(item.clone()));
            }
            LoadActivity { .. } => {
                let mut items = Vec::new();
                let mut open = self.messages.borrow_mut();
                for room in self.rooms.borrow().iter().filter(|room| room.membership == Membership::Joined) {
                    let list = open.entry(room.id.clone()).or_insert_with(|| timeline(&room.id));
                    items.extend(
                        list.iter()
                            .rev()
                            .filter_map(|v| {
                                let TimelineItem::Message(m) = v else { return None };
                                if m.mine {
                                    return None;
                                }
                                let message = FoundMessage {
                                    sender: m.sender.clone(),
                                    timestamp_ms: m.timestamp_ms,
                                    content: Self::preview(&m.body),
                                    event: m.event.clone()?,
                                    attachment: None,
                                };
                                let thread = match &m.thread {
                                    Some(ThreadRelation::Reply { root }) => Some(root.clone()),
                                    _ => None,
                                };
                                Some(ActivityItem {
                                    room: room.id.clone(),
                                    message,
                                    read: room.unread == 0 && !m.mentions_me,
                                    highlighted: m.mentions_me,
                                    thread,
                                })
                            })
                            .take(3),
                    );
                }
                items.sort_by_key(|item| std::cmp::Reverse(item.message.timestamp_ms));
                return Ok(Outcome::Activity(ActivityPage { items: items.into(), next: None }));
            }
            BrowseDirectory { query, .. } => {
                let english = flag("en");
                let entries = [
                    (
                        sample("Quintal"),
                        if english {
                            "Gardening and public parks."
                        } else {
                            "Hortas, jardins e praças perto de casa."
                        },
                        "#quintal:salve.test",
                        true,
                        321,
                        DirectoryAction::Join,
                    ),
                    (
                        sample("Vôlei de domingo"),
                        if english {
                            "Find a team and arrange a game."
                        } else {
                            "Monte seu time e combine a próxima partida."
                        },
                        "#volei:salve.test",
                        false,
                        49,
                        DirectoryAction::RequestInvite,
                    ),
                    (
                        sample("Clube do Livro"),
                        if english {
                            "Monthly reading group."
                        } else {
                            "Um livro e uma roda de conversa por mês."
                        },
                        "#livro:salve.test",
                        false,
                        68,
                        DirectoryAction::Join,
                    ),
                ];
                let query = query.to_lowercase();
                let items = entries
                    .into_iter()
                    .filter(|(name, topic, alias, ..)| {
                        [name, topic, alias].iter().any(|s| s.to_lowercase().contains(&query))
                    })
                    .map(|(name, topic, alias, space, members, action)| DirectoryRoom {
                        id: RoomId::new(name),
                        name: name.into(),
                        topic: topic.into(),
                        alias: Some(alias.into()),
                        space,
                        members,
                        action,
                    })
                    .collect();
                return Ok(Outcome::Directory(DirectoryPage { items, next: None }));
            }
            SetInviteRequest { .. } | RespondToRequest { .. } => {}
            FindPeople { query } => {
                return Ok(Outcome::People(
                    (0..9)
                        .map(user)
                        .filter(|v| {
                            v.id.as_str().contains(&query.to_lowercase())
                                || v.name.to_lowercase().contains(&query.to_lowercase())
                        })
                        .collect(),
                ));
            }
            StartDirect(user_id) if user_id == self.account.borrow().user_id => {
                let isolated = !flag("notes-locked") || self.rooms.borrow().iter().any(|r| r.kind.is_notes());
                let key = if isolated { "notes" } else { "locked-notes" };
                let mut r = room(key, RoomKind::Notes { isolated });
                let id = r.id.clone();
                if !self.rooms.borrow().iter().any(|r| r.id == id) {
                    r.member_count = if isolated { 1 } else { 2 };
                    r.permissions = Permissions { send: isolated, pin: isolated, ..Default::default() };
                    self.rooms.borrow_mut().insert(0, Arc::new(r));
                    self.messages.borrow_mut().insert(id.clone(), Vec::new());
                    self.refresh_rooms();
                }
                return Ok(Outcome::Room(id));
            }
            StartDirect(user_id) => {
                if let Some(person) = (0..9).map(user).find(|p| p.id == user_id) {
                    let id = RoomId::new(person.name.clone());
                    if !self.rooms.borrow().iter().any(|r| r.id == id) {
                        let mut r = room(
                            &person.name,
                            RoomKind::Direct {
                                with: person.clone(),
                                presence: Presence::Online,
                                status: None,
                            },
                        );
                        r.avatar = person.avatar;
                        self.rooms.borrow_mut().insert(0, Arc::new(r));
                        self.refresh_rooms();
                    }
                    return Ok(Outcome::Room(id));
                }
            }
            CreateGroup { name, avatar, .. } => {
                let mut r = room(&name, RoomKind::Group);
                r.id = self.new_room_id(&name);
                r.avatar = avatar.map(|_| MediaId::new("game"));
                let id = r.id.clone();
                self.rooms.borrow_mut().insert(0, Arc::new(r));
                self.messages.borrow_mut().insert(id.clone(), Vec::new());
                self.refresh_rooms();
                return Ok(Outcome::Room(id));
            }
            JoinByAddress(name) => {
                let r = room(&name, RoomKind::Group);
                let id = r.id.clone();
                self.rooms.borrow_mut().insert(0, Arc::new(r));
                self.refresh_rooms();
                return Ok(Outcome::Room(id));
            }
            CreateCommunity { name, avatar, default_channels } => {
                let mut c = communities()[0].as_ref().clone();
                c.name = name.clone();
                c.avatar = avatar.map(|_| MediaId::new("game"));
                c.id = RoomId::new(name);
                let id = c.id.clone();
                c.categories = Arc::default();
                if let Some(labels) = default_channels {
                    if flag("late-channels") {
                        self.delay(3200, Delayed::Channels(id.clone(), labels));
                    } else {
                        c.categories = self.initial_channels(&id, &labels);
                    }
                }
                self.spaces.borrow_mut().push(Arc::new(c));
                self.refresh_rooms();
                return Ok(Outcome::Community {
                    id,
                    missing: if flag("partial") {
                        Arc::from(["geral".into(), "avisos".into()])
                    } else {
                        Arc::default()
                    },
                });
            }
            OrganizeSpace { community, change } => {
                if let Some(c) = self.spaces.borrow_mut().iter_mut().find(|c| c.id == community) {
                    let mut cats = c.categories.to_vec();
                    match change {
                        SpaceChange::PlaceBefore { category, later, earlier } => {
                            if let (Some(a), Some(b)) = (
                                cats.iter().position(|c| c.id.as_ref() == Some(&earlier)),
                                cats.iter().position(|c| c.id.as_ref() == Some(&later)),
                            ) {
                                cats.swap(a, b);
                            } else if let Some(cat) = cats.iter_mut().find(|c| c.id == category) {
                                let items = Arc::make_mut(&mut cat.channels);
                                if let (Some(a), Some(b)) = (
                                    items.iter().position(|ch| ch.id == earlier),
                                    items.iter().position(|ch| ch.id == later),
                                ) {
                                    items.swap(a, b);
                                }
                            }
                        }
                        SpaceChange::MoveChannel { channel, from, to } => {
                            if to.is_none() && cats.iter().all(|c| c.id.is_some()) {
                                cats.insert(
                                    0,
                                    Category { id: None, name: "".into(), channels: Arc::default() },
                                );
                            }
                            if let Some(source) = cats.iter_mut().find(|c| c.id == from)
                                && let Some(i) = source.channels.iter().position(|item| item.id == channel)
                            {
                                let mut list = source.channels.to_vec();
                                let item = list.remove(i);
                                source.channels = list.into();
                                if let Some(target) = cats.iter_mut().find(|c| c.id == to) {
                                    let mut list = target.channels.to_vec();
                                    list.push(item);
                                    target.channels = list.into();
                                }
                            }
                        }
                    }
                    Arc::make_mut(c).categories = cats.into();
                }
                self.refresh_rooms();
            }
            CreateCategory { community, name } => {
                if let Some(c) = self.spaces.borrow_mut().iter_mut().find(|c| c.id == community) {
                    let mut cats = c.categories.to_vec();
                    cats.push(Category {
                        id: Some(RoomId::new(name.clone())),
                        name,
                        channels: Arc::default(),
                    });
                    Arc::make_mut(c).categories = cats.into()
                }
                self.refresh_rooms()
            }
            CreateChannel { community, category, name, kind, access } => {
                let mut r = room(
                    &name,
                    match kind {
                        ChannelKind::Voice => RoomKind::Voice,
                        ChannelKind::Text => RoomKind::Text,
                        ChannelKind::Announcements => RoomKind::Announcements,
                    },
                );
                r.id = self.new_room_id(&format!("{}/{name}", community.as_str()));
                if let Some(c) = self.spaces.borrow_mut().iter_mut().find(|c| c.id == community)
                    && let Some(cat) =
                        Arc::make_mut(&mut Arc::make_mut(c).categories).iter_mut().find(|c| c.id == category)
                {
                    let mut channels = cat.channels.to_vec();
                    channels.push(Channel {
                        id: r.id.clone(),
                        name,
                        kind,
                        access: ChannelAccess::Joined,
                        restricted: matches!(access, Access::InviteOnly | Access::Request),
                    });
                    cat.channels = channels.into()
                }
                let id = r.id.clone();
                self.messages.borrow_mut().insert(
                    id.clone(),
                    vec![TimelineItem::Notice {
                        id: MessageId::new("created"),
                        who: user(4),
                        notice: Notice::Created,
                        timestamp_ms: NOW,
                    }],
                );
                self.rooms.borrow_mut().push(Arc::new(r));
                return Ok(Outcome::Room(id));
            }
            Join(id) => {
                if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|r| r.id == id) {
                    Arc::make_mut(r).membership = Membership::Joined;
                }
                if let Some(c) = self.spaces.borrow_mut().iter_mut().find(|c| c.id == id) {
                    Arc::make_mut(c).membership = Membership::Joined;
                }
                self.refresh_rooms();
                return Ok(Outcome::Room(id));
            }
            Leave(id) => {
                self.rooms.borrow_mut().retain(|r| r.id != id);
                self.spaces.borrow_mut().retain(|c| c.id != id);
                self.refresh_rooms()
            }
            MakeInviteLink(id) => return Ok(Outcome::Link(format!("https://matrix.to/#/{id}").into())),
            UpdateRoom { room, name, topic, access } => {
                for c in self.spaces.borrow_mut().iter_mut() {
                    if c.id == room {
                        let c = Arc::make_mut(c);
                        if let Some(n) = &name {
                            c.name = n.clone()
                        }
                        if topic.is_some() {
                            c.topic = topic.clone()
                        }
                        c.access = access.or(c.access)
                    } else if let Some(n) = &name {
                        for cat in Arc::make_mut(&mut Arc::make_mut(c).categories) {
                            for ch in Arc::make_mut(&mut cat.channels) {
                                if ch.id == room {
                                    ch.name = n.clone()
                                }
                            }
                        }
                    }
                }
                if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|v| v.id == room) {
                    let r = Arc::make_mut(r);
                    r.access = access.or(r.access);
                    if topic.is_some() {
                        r.topic = topic;
                    }
                    if let Some(name) = name {
                        r.name = name
                    }
                }
                self.refresh_rooms()
            }
            SetRoomNickname { room, name } => {
                if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|v| v.id == room) {
                    Arc::make_mut(r).nickname = Some(name.as_str().into());
                }
                self.refresh_rooms()
            }
            KeywordAlerts(change) => {
                let mut words = self.keywords.borrow_mut();
                match change {
                    KeywordChange::Inspect => {}
                    KeywordChange::Add(word) => {
                        if !words.iter().any(|w| w.same_text(word.as_str())) {
                            words.insert(0, word);
                        }
                    }
                    KeywordChange::Remove(word) => words.retain(|w| *w != word),
                }
                return Ok(Outcome::KeywordAlerts(words.as_slice().into()));
            }
            SetNotifications { room, mode } => {
                if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|v| v.id == room) {
                    Arc::make_mut(r).notify = mode
                }
                self.refresh_rooms()
            }
            WatchMembers(id) => self.members(id),
            SetRole { room, user, role } => {
                if let Some(v) = self.members.borrow_mut().iter_mut().find(|v| v.person.id == user) {
                    v.role = role
                }
                self.members(room)
            }
            Kick { room, user, .. } | Unban { room, user } => {
                self.members.borrow_mut().retain(|v| v.person.id != user);
                self.members(room)
            }
            Ban { room, user, .. } => {
                if let Some(v) = self.members.borrow_mut().iter_mut().find(|v| v.person.id == user) {
                    v.state = MemberState::Banned
                }
                self.members(room)
            }
            OpenTimeline(id) => {
                if self.once("error") {
                    return Err(Failure::new(FailureKind::ConnectionLost, "demo"));
                }
                self.history(id, |_| {})
            }
            ListThreads { room, filter, .. } => {
                let mut open = self.messages.borrow_mut();
                let list = open.entry(room.clone()).or_insert_with(|| timeline(&room));
                let preview = |m: &Message| {
                    Some(FoundMessage {
                        sender: m.sender.clone(),
                        timestamp_ms: m.timestamp_ms,
                        content: Self::preview(&m.body),
                        event: m.event.clone()?,
                        attachment: None,
                    })
                };
                let mut items = Vec::new();
                for item in list.iter() {
                    let TimelineItem::Message(m) = item else { continue };
                    let Some(ThreadRelation::Root { replies }) = m.thread else { continue };
                    let Some(root) = preview(m) else { continue };
                    let mut participated = m.mine;
                    let mut latest = None;
                    for reply in list.iter() {
                        if let TimelineItem::Message(r) = reply
                            && matches!(&r.thread, Some(ThreadRelation::Reply {root:id}) if id==&root.event)
                        {
                            participated |= r.mine;
                            latest = preview(r);
                        }
                    }
                    if filter == ThreadFilter::All || participated {
                        items.push(ThreadEntry { root, replies, latest });
                    }
                }
                items.sort_by_key(|item| {
                    std::cmp::Reverse(item.latest.as_ref().unwrap_or(&item.root).timestamp_ms)
                });
                return Ok(Outcome::Threads(ThreadPage { items: items.into(), next: None }));
            }
            OpenThread(thread) | LoadThreadHistory(thread) => self.thread(thread),
            CloseThread(_) | ReadThread { .. } => {}
            ReplyInThread { thread, text } => {
                self.serial.set(self.serial.get() + 1);
                self.history(thread.room.clone(), |items| {
                    for item in &mut *items {
                        if let TimelineItem::Message(m) = item
                            && m.event.as_ref() == Some(&thread.root)
                        {
                            let count = match m.thread {
                                Some(ThreadRelation::Root { replies }) => replies + 1,
                                _ => 1,
                            };
                            Arc::make_mut(m).thread = Some(ThreadRelation::Root { replies: count });
                        }
                    }
                    let mut m = message(4, 0, &text);
                    m.id = MessageId::new(format!("thread-{}", self.serial.get()));
                    m.event = Some(EventId::new(m.id.as_str()));
                    m.thread = Some(ThreadRelation::Reply { root: thread.root.clone() });
                    items.push(TimelineItem::Message(Arc::new(m)));
                });
                self.thread(thread);
            }
            LoadTextDrafts => return Ok(Outcome::TextDrafts(vec![])),
            SaveTextDraft(_) => {}
            SendText { room, text, reply_to, .. } => self.post(room, Self::chat_text(text), reply_to),
            SendEmote { room, text, reply_to, .. } => {
                self.post_message(room, Self::chat_text(text), reply_to, true)
            }
            SendLocation { room, place, reply_to } => self.post(room, Body::Location(place), reply_to),
            CreatePoll { room, poll } => {
                let votes = (!poll.hide_results).then_some(0);
                let max_selections = if poll.multiple { poll.options.len() } else { 1 };
                let options = poll
                    .options
                    .into_iter()
                    .enumerate()
                    .map(|(i, text)| PollOption { id: i.to_string().into(), text, selected: false, votes })
                    .collect();
                self.post(
                    room,
                    Body::Poll(Poll {
                        question: poll.question,
                        options,
                        max_selections,
                        closed: false,
                        voters: votes,
                    }),
                    None,
                )
            }
            Vote { room, event, answers } => self.history(room, |items| {
                for item in items {
                    if let TimelineItem::Message(message) = item
                        && message.event.as_ref() == Some(&event)
                        && let Body::Poll(poll) = &mut Arc::make_mut(message).body
                        && poll.accepts(&answers)
                    {
                        let had_vote = poll.options.iter().any(|o| o.selected);
                        if let Some(voters) = &mut poll.voters {
                            *voters = *voters - u32::from(had_vote) + u32::from(!answers.is_empty());
                        }
                        for option in Arc::make_mut(&mut poll.options) {
                            let selected = answers.contains(&option.id);
                            if let Some(votes) = &mut option.votes {
                                *votes = *votes - u32::from(option.selected) + u32::from(selected);
                            }
                            option.selected = selected;
                        }
                        break;
                    }
                }
            }),
            EndPoll { room, event, .. } => self.history(room, |items| {
                for item in items {
                    if let TimelineItem::Message(message) = item
                        && message.event.as_ref() == Some(&event)
                        && message.mine
                        && let Body::Poll(poll) = &mut Arc::make_mut(message).body
                    {
                        poll.closed = true;
                        if poll.voters.is_none() {
                            poll.voters = Some(u32::from(poll.options.iter().any(|o| o.selected)));
                            for option in Arc::make_mut(&mut poll.options) {
                                option.votes = Some(u32::from(option.selected));
                            }
                        }
                        break;
                    }
                }
            }),
            SendFile { room, file, caption, reply_to } => {
                if self.once("upload-failure") {
                    return Err(Failure::new(FailureKind::FileTooLarge { limit_bytes: None }, "demo"));
                }
                let mut v = media("game", &file.file_name, &file.mime);
                v.size_bytes = Some(file.bytes.len() as u64);
                Self::caption(&mut v, caption);
                let body = if file.mime.starts_with("image/") { Body::Image(v) } else { Body::File(v) };
                self.post(room, body, reply_to)
            }
            LoadStickerPacks(_) => return Ok(Outcome::StickerPacks(Arc::default())),
            SetStickerPackEnabled { .. } => {}
            SendSticker { room, source, reply_to } => {
                let StickerSource::Image { file, description } = source else {
                    return Err(Failure::new(FailureKind::InvalidSticker, "demo"));
                };
                let id = format!("art-{}", self.stickers.borrow().len());
                let mut item = media(&id, "sticker.png", &file.mime);
                item.caption = Some(description);
                item.size_bytes = Some(file.bytes.len() as u64);
                item.width = Some(192);
                item.height = Some(192);
                self.stickers.borrow_mut().insert(item.id.clone(), file.bytes);
                self.post(room, Body::Sticker(item), reply_to)
            }
            SendVoice { room, recording, reply_to } => {
                let mut v = media("audio", "voz.wav", "audio/wav");
                v.duration_ms = Some(recording.duration_ms);
                self.post(room, Body::Voice { media: v, waveform: recording.waveform }, reply_to)
            }
            EditMessage { .. } if self.once("edit-failure") => {
                return Err(Failure::new(FailureKind::Offline, "demo"));
            }
            EditMessage { room, message, text, .. } => self.edit(room, message, |m| {
                Self::edit_body(&mut m.body, text);
                m.edited = true
            }),
            DeleteMessage { room, message, .. } => self.edit(room, message, |m| {
                m.body = Body::Deleted;
                m.can_delete = false;
                m.can_edit = false
            }),
            ToggleReaction { room, message, key } => self.edit(room, message, |m| {
                let mut v = m.reactions.to_vec();
                if let Some(r) = v.iter_mut().find(|r| r.key == key) {
                    r.mine = !r.mine;
                    let mut people = r.people.to_vec();
                    if r.mine {
                        people.push(user(4))
                    } else {
                        people.retain(|p| p.id != user(4).id)
                    }
                    r.people = people.into()
                } else {
                    v.push(Reaction { pending: false, key, people: Arc::from([user(4)]), mine: true })
                }
                v.retain(|r| !r.people.is_empty());
                m.reactions = v.into()
            }),
            LoadMedia(id) => {
                if let Some(bytes) = self.stickers.borrow().get(&id) {
                    return Ok(Outcome::Media(Arc::clone(bytes)));
                }
                if flag("300") {
                    eprintln!("media {id}")
                }
                if id.as_str() == "game" && self.once("media-failure") {
                    return Err(Failure::new(FailureKind::Offline, "demo"));
                }
                if let Some(n) = id.as_str().strip_prefix("member-").and_then(|s| s.parse::<usize>().ok()) {
                    return Ok(Outcome::Media(self.media.images[&(n % 9).to_string()].clone()));
                }
                return Ok(Outcome::Media(self.media.images.get(id.as_str()).cloned().unwrap_or_default()));
            }
            JoinCall { room, microphone, camera, .. } => {
                self.emit(Event::IncomingCall(None));
                if flag("other-window") {
                    self.emit(Event::Call(None));
                    self.emit(Event::CallFailed {
                        room,
                        failure: Failure::new(FailureKind::OpenedElsewhere, "demo"),
                    });
                    return Ok(Outcome::Done);
                }
                if self.once("drop") {
                    self.emit(Event::Call(None));
                    self.emit(Event::CallFailed {
                        room,
                        failure: Failure::new(FailureKind::ConnectionLost, "demo"),
                    });
                    return Err(Failure::new(FailureKind::ConnectionLost, "demo"));
                }
                let mut c = call(room);
                c.microphone = microphone;
                if self.once("disconnect") {
                    c.phase = CallPhase::Reconnecting;
                    c.share = ShareState::Interrupted;
                    c.problem = Some(Failure::new(FailureKind::ConnectionLost, "demo"));
                }
                if flag("no-sfu") {
                    c.phase = CallPhase::Reconnecting;
                    c.problem = Some(Failure::new(FailureKind::ConnectionLost, "demo"))
                }
                if flag("duplicate") {
                    let people = Arc::make_mut(&mut c.participants);
                    people[2].person = user(0);
                    people[2].deafened = true;
                    people[3].connected = false;
                }
                if flag("connecting") {
                    c.phase = CallPhase::Connecting;
                    for v in Arc::make_mut(&mut c.participants) {
                        v.connected = false;
                        v.microphone = None
                    }
                }
                if flag("headset") {
                    let v = &mut Arc::make_mut(&mut c.participants)[1];
                    v.deafened = true;
                    v.microphone = Some(false);
                }
                if flag("server") {
                    c.phase = CallPhase::Reconnecting;
                    c.problem = Some(Failure::new(FailureKind::ServerUnavailable, "demo"))
                }
                if flag("other") {
                    let p = &mut Arc::make_mut(&mut c.participants)[1];
                    p.person = user(4);
                    p.volume_percent = 0;
                }
                let me = &mut Arc::make_mut(&mut c.participants)[0];
                me.microphone = Some(microphone && !flag("slow") && !flag("microphone"));
                if flag("slow") && microphone && !flag("microphone") {
                    self.delay(1800, Delayed::Microphone(c.room.clone()));
                }
                me.camera = camera.then(|| TrackId::new("cam"));
                if flag("camera") {
                    c.problem = Some(Failure::new(FailureKind::CameraDenied, "demo"))
                }
                if flag("microphone") {
                    c.microphone = false;
                    c.problem = Some(Failure::new(FailureKind::MicrophoneDenied, "demo"))
                }
                if flag("denied") {
                    c.problem = Some(Failure::new(FailureKind::CaptureDenied, "demo"))
                }
                if flag("no-video") {
                    me.camera = Some(TrackId::new("sem-imagem"));
                }
                if flag("declined") || flag("timed-out") || flag("answered") {
                    c.phase = CallPhase::Ringing;
                    c.room = RoomId::new("Bia Santos");
                    c.participants = c.participants[..1].into();
                } else if flag("direct") {
                    c.room = RoomId::new("Bia Santos");
                    c.participants = c.participants[..2].into();
                }
                if flag("share-failure") {
                    c.problem = Some(Failure::new(FailureKind::ShareSourceClosed, "demo"))
                }
                if flag("sharing") {
                    c.share = ShareState::On {
                        title: Some("Curva do Sol".into()),
                        preview: Some(TrackId::new("race")),
                        audio: ShareAudio::None,
                    }
                }
                if flag("starting") || flag("publish") {
                    c.share = ShareState::Starting;
                }
                if flag("interrupted") || flag("resume") || flag("lose") {
                    c.phase = CallPhase::Reconnecting;
                    c.share = ShareState::Interrupted;
                }
                if flag("no-stream") {
                    c.problem = Some(Failure::new(FailureKind::ShareLost, "demo"));
                }
                if flag("unknown-mic") {
                    let peer = &mut Arc::make_mut(&mut c.participants)[2];
                    peer.microphone = None;
                    peer.speaking = false;
                }
                if c.phase == CallPhase::Reconnecting && !flag("resume") && !flag("lose") {
                    for v in Arc::make_mut(&mut c.participants).iter_mut().skip(1) {
                        v.microphone = None;
                        v.speaking = false;
                    }
                }
                if flag("watch") {
                    c.watching = Some(TrackId::new("race"))
                }
                self.call.replace(Some(c));
                self.publish_call()
            }
            LeaveCall => {
                self.call.replace(None);
                self.publish_call()
            }
            DeclineCall(_) => self.emit(Event::IncomingCall(None)),
            PushToTalk { room, pressed } => self.change_call(|c| {
                if c.room == room && !c.deafened && c.phase == CallPhase::Connected {
                    c.microphone = pressed;
                    Arc::make_mut(&mut c.participants)[0].microphone = Some(pressed);
                }
            }),
            SetMicrophone(on) => self.change_call(|c| {
                if on {
                    c.deafened = false
                }
                self.muted_by_deafen.set(false);
                c.microphone = on;
                Arc::make_mut(&mut c.participants)[0].microphone = Some(on)
            }),
            SetCamera(on) => self.change_call(|c| {
                Arc::make_mut(&mut c.participants)[0].camera = on.then(|| TrackId::new("cam"))
            }),
            RefreshShareSources => {
                if flag("thumbnails") {
                    self.serial.set(self.serial.get() + 1)
                }
                let sources = ["Curva do Sol", "Notas da partida", "Tela 1 · Principal", "Tela 2"]
                    .iter()
                    .enumerate()
                    .map(|(i, name)| ShareSource {
                        id: ShareSourceId::new(i.to_string()),
                        kind: if i < 2 { ShareSourceKind::Window } else { ShareSourceKind::Screen },
                        title: sample(name).into(),
                        thumbnail: (i % 2 == 0 || (flag("thumbnails") && self.serial.get() % 2 == 1))
                            .then(|| self.media.race.clone()),
                        audio: if flag("audio") {
                            Arc::from([ShareAudio::Application, ShareAudio::None])
                        } else {
                            Arc::from([ShareAudio::None])
                        },
                    })
                    .collect();
                self.emit(Event::SharePicker(SharePicker::Sources(sources)))
            }
            StartShare { audio, .. } => self.change_call(|c| {
                c.problem = None;
                c.share = ShareState::On {
                    title: Some("Curva do Sol".into()),
                    preview: Some(TrackId::new("race")),
                    audio,
                }
            }),
            StopShare => self.change_call(|c| c.share = ShareState::Off),
            Watch(track) => self.change_call(|c| c.watching = Some(track)),
            StopWatching => self.change_call(|c| c.watching = None),
            SetParticipantVolume { user, percent } => self.change_call(|c| {
                for v in Arc::make_mut(&mut c.participants) {
                    if !v.me && v.person.id == user {
                        v.volume_percent = percent
                    }
                }
            }),
            SetShareVolume { track, percent } => self.change_call(|c| {
                for v in Arc::make_mut(&mut c.participants) {
                    if let Some(sh) = &mut v.share
                        && sh.track == track
                    {
                        sh.volume_percent = percent
                    }
                }
            }),
            SetMicrophoneProcessing(_) => {}
            SelectMicrophone(id) => {
                self.devices.borrow_mut().microphone = id;
                self.emit(Event::MediaDevices(self.devices.borrow().clone()))
            }
            SelectSpeaker(id) => {
                self.devices.borrow_mut().speaker = id;
                self.emit(Event::MediaDevices(self.devices.borrow().clone()))
            }
            SelectCamera(id) => {
                self.devices.borrow_mut().camera = id;
                self.emit(Event::MediaDevices(self.devices.borrow().clone()))
            }
            RefreshMediaDevices => self.emit(Event::MediaDevices(self.devices.borrow().clone())),
            MarkRead(id) | ReadThrough { room: id, .. } => {
                eprintln!("read {id}");
                let mut changed = false;
                if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|r| r.id == id && r.unread > 0) {
                    let room = Arc::make_mut(r);
                    room.unread = 0;
                    room.mentions = 0;
                    changed = true;
                }
                if changed {
                    self.refresh_rooms()
                }
            }
            Invite { room, users } => {
                let mut members = self.members.borrow_mut();
                for person in (0..NAMES.len()).map(user).filter(|person| users.contains(&person.id)) {
                    if !members.iter().any(|v| v.person.id == person.id) {
                        members.push(Member {
                            person,
                            role: Role::Member,
                            presence: Presence::Offline,
                            state: MemberState::Invited,
                            can_moderate: true,
                        });
                    }
                }
                drop(members);
                self.members(room)
            }
            RetrySend { room, message } => {
                self.queue
                    .borrow_mut()
                    .retain(|(_, task)| !matches!(task,Delayed::Delivery(r,m,_) if *r==room&&*m==message));
                self.edit(room.clone(), message.clone(), |m| {
                    m.delivery = Delivery::Sending { progress_percent: None }
                });
                self.delay(2250, Delayed::Delivery(room, message, 5))
            }
            DiscardFailed { room, message } => {
                self.queue
                    .borrow_mut()
                    .retain(|(_, task)| !matches!(task, Delayed::Delivery(r,m,_) if *r==room && *m==message));
                self.history(room.clone(), |items| {
                    items.retain(|i| !matches!(i,TimelineItem::Message(m) if m.id==message))
                });
                if flag("send-failure")
                    && self.serial.get() == 1
                    && let Some(r) = self.rooms.borrow_mut().iter_mut().find(|r| r.id == room)
                {
                    Arc::make_mut(r).latest =
                        rooms().into_iter().find(|r| r.id == room).and_then(|r| r.latest.clone());
                }
                self.refresh_rooms()
            }
            LoadOlder(id) => self.history(id, |items| {
                eprintln!("history: older");
                items.splice(0..0, older_page());
            }),
            SetTyping { typing: true, .. } if self.once("network-drop") => {
                return Err(Failure::new(FailureKind::ConnectionLost, "demo"));
            }
            SetChatPrivacy(_) | CloseTimeline(_) | SetTyping { .. } | UnwatchMembers(_) => {}
        }
        Ok(Outcome::Done)
    }
}
impl Backend for Demo {
    fn video(&self) -> Rc<dyn VideoOutput> {
        self.media.clone()
    }
    fn send(&self, request: RequestId, command: Command) {
        if flag("late-sync")
            && let Command::Join(id) = &command
        {
            self.emit(Event::Finished { request, result: Ok(Outcome::Room(id.clone())) });
            self.delay(3200, Delayed::Sync(id.clone()));
            return;
        }
        if flag("slow") || flag("refuse") || flag("slow-queue") {
            match &command {
                Command::ToggleReaction { room, message, .. }
                | Command::DeleteMessage { room, message, .. }
                | Command::EditMessage { room, message, .. } => {
                    let mut old = None;
                    self.edit(room.clone(), message.clone(), |m| {
                        old = Some(Arc::new(m.clone()));
                        match &command {
                            Command::ToggleReaction { key, .. } => {
                                let mut v = m.reactions.to_vec();
                                if let Some(r) = v.iter_mut().find(|r| r.key == *key) {
                                    r.mine = !r.mine;
                                    r.pending = true;
                                    let mut users = r.people.to_vec();
                                    if r.mine {
                                        users.push(user(4))
                                    } else {
                                        users.retain(|v| v.id != user(4).id)
                                    }
                                    r.people = users.into()
                                } else {
                                    v.push(Reaction {
                                        key: key.clone(),
                                        pending: true,
                                        mine: true,
                                        people: Arc::from([user(4)]),
                                    })
                                }
                                m.reactions = v.into()
                            }
                            Command::EditMessage { text, .. } => {
                                Self::edit_body(&mut m.body, text.clone());
                                m.change = Some(Change::Editing)
                            }
                            Command::DeleteMessage { .. } => m.change = Some(Change::Deleting),
                            _ => {}
                        }
                    });
                    if let Some(old) = old {
                        let room = room.clone();
                        self.delay(
                            if flag("slow-queue") { 11500 } else { 3000 },
                            Delayed::Commit(request, command, room, old),
                        );
                        return;
                    }
                }
                _ => {}
            }
        }
        if flag("slow") {
            self.delay(3000, Delayed::Request(request, command))
        } else {
            self.execute(request, command)
        }
    }
}
impl Demo {
    /// Takes back only what `command` showed early, keeping other changes still in flight.
    fn revert(m: &mut Message, old: &Message, command: &Command) {
        match command {
            Command::ToggleReaction { key, .. } => {
                let mut v = m.reactions.to_vec();
                let shown = v.iter().position(|r| r.key == *key);
                match (shown, old.reactions.iter().find(|r| r.key == *key)) {
                    (Some(i), Some(before)) => v[i] = before.clone(),
                    (Some(i), None) => {
                        v.remove(i);
                    }
                    (None, Some(before)) => v.push(before.clone()),
                    (None, None) => {}
                }
                m.reactions = v.into()
            }
            Command::EditMessage { .. } => {
                m.body = old.body.clone();
                m.change = None
            }
            Command::DeleteMessage { .. } => m.change = None,
            _ => {}
        }
    }
    fn delay(&self, ms: u64, task: Delayed) {
        self.queue.borrow_mut().push((Instant::now() + std::time::Duration::from_millis(ms), task))
    }
    pub(super) fn poll(&self) {
        let now = Instant::now();
        loop {
            let Some(i) = self.queue.borrow().iter().position(|(at, _)| now >= *at) else { break };
            let (_, task) = self.queue.borrow_mut().remove(i);
            match task {
                Delayed::Confirm(request) => {
                    self.emit(Event::Finished { request, result: Ok(Outcome::Done) })
                }
                Delayed::Channels(id, labels) => {
                    if let Some(space) = self.spaces.borrow_mut().iter_mut().find(|c| c.id == id) {
                        Arc::make_mut(space).categories = self.initial_channels(&id, &labels);
                    }
                    self.refresh_rooms()
                }
                Delayed::Sync(id) => {
                    let _ = self.handle(Command::Join(id));
                }
                Delayed::Request(id, cmd) => self.execute(id, cmd),
                Delayed::Commit(id, cmd, room, old) => {
                    self.edit(room, old.id.clone(), |m| Self::revert(m, &old, &cmd));
                    if flag("refuse") && !(flag("delete") && matches!(cmd, Command::DeleteMessage { .. })) {
                        self.emit(Event::Finished {
                            request: id,
                            result: Err(Failure::new(FailureKind::PermissionDenied, "demo")),
                        });
                    } else {
                        self.execute(id, cmd)
                    }
                }
                Delayed::Microphone(room) => {
                    if self.call.borrow().as_ref().is_some_and(|c| c.room == room) {
                        self.change_call(|c| {
                            Arc::make_mut(&mut c.participants)[0].microphone = Some(c.microphone)
                        })
                    }
                }
                Delayed::Delivery(room, id, n) => {
                    if n >= 5 {
                        if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|r| r.id == room)
                            && let Some(preview) = &mut Arc::make_mut(r).latest
                        {
                            preview.pending = false
                        }
                        self.refresh_rooms()
                    }
                    self.edit(room, id, |m| {
                        if n >= 5 {
                            m.event = Some(EventId::new(m.id.as_str()));
                        }
                        m.delivery = match n {
                            6 => Delivery::Read { by: 1 },
                            5 => Delivery::Sent,
                            _ => Delivery::Sending {
                                progress_percent: (!matches!(m.body, Body::Text(_))).then_some(n * 25),
                            },
                        };
                    })
                }
            }
        }
    }
    fn execute(&self, request: RequestId, command: Command) {
        if flag("fail")
            && !matches!(
                command,
                Command::OpenTimeline(_)
                    | Command::CloseTimeline(_)
                    | Command::SetTyping { .. }
                    | Command::LoadMedia(_)
                    | Command::WatchMembers(_)
                    | Command::UnwatchMembers(_)
                    | Command::MarkRead(_)
                    | Command::ReadThrough { .. }
                    | Command::RefreshMediaDevices
                    | Command::LoadOlder(_)
                    | Command::LoadNewer(_)
            )
            && !self.rejected.replace(true)
        {
            self.emit(Event::Finished {
                request,
                result: Err(Failure::new(FailureKind::ConnectionLost, "demo")),
            });
            return;
        }
        let channel = matches!(command, Command::CreateChannel { .. });
        let late = flag("echo")
            && matches!(
                command,
                Command::SendText { .. }
                    | Command::SendLocation { .. }
                    | Command::SendEmote { .. }
                    | Command::SendFile { .. }
                    | Command::SendVoice { .. }
                    | Command::LeaveCall
            );
        let result = self.handle(command);
        if late && result.is_ok() {
            self.delay(1900, Delayed::Confirm(request));
            return;
        }
        self.emit(Event::Finished { request, result });
        // Commands may complete before the next sync.
        if channel {
            self.refresh_rooms();
        }
    }
}

#[cfg(all(test, feature = "driver", not(target_arch = "wasm32")))]
#[test]
fn paste_images_and_open_a_matrix_message_link() {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{ClipboardItem, Image, ImageFormat, TestAppContext, VisualTestContext};
    let cx = TestAppContext::single();
    let (tx, events) = unbounded();
    let backend = Rc::new(Demo::new(tx));
    let room_id = RoomId::new("!cafe:salve.test");
    let mut cafe = room("Café", RoomKind::Group);
    cafe.id = room_id.clone();
    backend.rooms.borrow_mut().push(Arc::new(cafe));
    backend.boot();
    let platform = Rc::new(Desktop {
        start: Instant::now(),
        update: Rc::new(Update(Cell::new(false))),
        player: Rc::new(Playback::default()),
    });
    cx.update(|app| salve_ui::open(platform, Connected { backend: backend.clone(), events }, app));
    cx.run_until_parked();
    let mut window = VisualTestContext::from_window(cx.windows()[0], &cx);
    window.update(|w, app| {
        w.render_frame(app);
        assert!(w.try_find("composer-input").is_none(), "the inbox opens without reading any chat");
    });
    window.simulate_keystrokes("ctrl-k");
    window.run_until_parked();
    window.simulate_keystrokes("b i a enter");
    window.run_until_parked();
    window.update(|w, app| {
        w.render_frame(app);
        w.click("composer-input", app);
    });
    cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, GAME.to_vec())));
    window.simulate_keystrokes("ctrl-v");
    window.run_until_parked();
    window.simulate_keystrokes("ctrl-v");
    window.run_until_parked();
    assert_eq!(backend.serial.get(), 0);
    window.update(|w, app| {
        w.render_frame(app);
        assert!(w.try_find("upload-preview").is_some());
    });
    window.simulate_keystrokes("enter");
    window.run_until_parked();
    assert_eq!(backend.serial.get(), 2);
    window.update(|w, app| {
        w.render_frame(app);
        assert!(w.try_find("upload-preview").is_none());
    });
    assert!(backend.messages.borrow().values().any(
        |items| matches!(items.last(),Some(TimelineItem::Message(m)) if matches!(m.body, Body::Image(_)))
    ));
    // The composer must let someone send a Matrix link without navigating.
    // The switcher opens that same link on request.
    cx.write_to_clipboard(ClipboardItem::new_string(
        "https://matrix.to/#/%21cafe%3Asalve.test/%24old?via=salve.test".into(),
    ));
    window.simulate_keystrokes("ctrl-v");
    window.run_until_parked();
    assert!(backend.past.borrow().is_none());
    window.simulate_keystrokes("enter");
    window.run_until_parked();
    assert_eq!(backend.serial.get(), 3);
    window.simulate_keystrokes("ctrl-k");
    window.run_until_parked();
    window.simulate_keystrokes("ctrl-v");
    window.run_until_parked();
    window.simulate_keystrokes("enter");
    window.run_until_parked();
    assert_eq!(backend.past.borrow().as_ref(), Some(&room_id));
    assert_eq!(backend.serial.get(), 3);
}

#[cfg(all(test, feature = "driver", not(target_arch = "wasm32")))]
#[test]
fn delayed_reactions_leave_nothing_pending() {
    let (tx, _events) = unbounded();
    let demo = Demo::new(tx);
    let room = RoomId::new("geral");
    let message = MessageId::new("58-5");
    demo.history(room.clone(), |_| {});
    let mut snapshots = Vec::new();
    for key in ["👍", "🎉"] {
        demo.edit(room.clone(), message.clone(), |m| {
            snapshots.push((key, Arc::new(m.clone())));
            let mut v = m.reactions.to_vec();
            v.push(Reaction { key: key.into(), pending: true, mine: true, people: Arc::from([user(4)]) });
            m.reactions = v.into();
        });
    }
    for (key, old) in snapshots {
        let command =
            Command::ToggleReaction { room: room.clone(), message: message.clone(), key: key.into() };
        demo.delay(0, Delayed::Commit(RequestId(1), command, room.clone(), old));
    }
    demo.poll();
    demo.edit(room, message, |m| {
        assert_eq!(m.reactions.len(), 2);
        assert!(m.reactions.iter().all(|r| r.mine && !r.pending));
    });
}

#[cfg(all(test, feature = "driver", not(target_arch = "wasm32")))]
#[test]
fn search_lists_the_practice_message_once_after_older_history() {
    let (tx, _events) = unbounded();
    let demo = Demo::new(tx);
    let room = RoomId::new("Bia Santos");
    demo.handle(Command::LoadOlder(room.clone())).unwrap();
    let Outcome::Messages(found) = demo.results(room, Lookup::Text("curva do sol")) else {
        panic!("search returns messages");
    };
    assert_eq!(found.items.iter().filter(|m| m.event.as_str() == "old").count(), 1);
}

#[cfg(all(test, feature = "driver", not(target_arch = "wasm32")))]
#[test]
fn ignored_people_and_device_changes_accumulate() {
    let (tx, mut events) = unbounded();
    let demo = Demo::new(tx);
    for person in [user(0), user(1)] {
        demo.handle(Command::SetIgnored { user: person.id, ignored: true }).unwrap();
    }
    let ignored = std::iter::from_fn(|| events.try_recv().ok())
        .filter_map(|event| match event {
            Event::Ignored(people) => Some(people.len()),
            _ => None,
        })
        .last();
    assert_eq!(ignored, Some(2));
    let notebook = DeviceId::new("NOTEBOOK");
    demo.handle(Command::SignOutDevice { device: notebook, password: Some(Secret::new("demo")) }).unwrap();
    demo.handle(Command::RenameDevice { device: DeviceId::new("DESKTOP"), name: "PC".into() }).unwrap();
    assert_eq!(demo.security.borrow().devices.len(), 1);
}

#[cfg(all(test, feature = "driver", not(target_arch = "wasm32")))]
#[test]
fn a_new_channel_named_like_a_room_keeps_its_history() {
    let (tx, _events) = unbounded();
    let demo = Demo::new(tx);
    let geral = RoomId::new("geral");
    demo.history(geral.clone(), |_| {});
    let before = demo.messages.borrow()[&geral].len();
    let community = demo.spaces.borrow()[0].id.clone();
    let created = demo.handle(Command::CreateChannel {
        community,
        category: None,
        name: "geral".into(),
        kind: ChannelKind::Text,
        access: Access::InviteOnly,
    });
    assert!(matches!(created, Ok(Outcome::Room(id)) if id != geral));
    assert_eq!(demo.messages.borrow()[&geral].len(), before);
}
