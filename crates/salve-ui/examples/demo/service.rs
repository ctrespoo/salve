use super::*;

enum Delayed {
    Commit(RequestId, Command, RoomId, Arc<Message>),
    Request(RequestId, Command),
    Confirm(RequestId),
    Sync(RoomId),
    Microphone(RoomId),
    Delivery(RoomId, MessageId, u8),
    Channels(RoomId),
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
    members: RefCell<Vec<Member>>,
    devices: RefCell<MediaDevices>,
    serial: Cell<u64>,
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
        let mut m = message(if i % 2 == 0 { 4 } else { 0 }, 470 - i as i64 * 10, text);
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
            members: RefCell::new(members().to_vec()),
            devices: RefCell::new(MediaDevices {
                speakers: Arc::from([
                    MediaDevice { id: MediaDeviceId::new("fonte-1"), name: "Headset".into() },
                    MediaDevice { id: MediaDeviceId::new("fonte-2"), name: "Monitor".into() },
                ]),
                speaker: flag("saida").then(|| MediaDeviceId::new("fonte-1")),
                microphones: Arc::from([MediaDevice { id: MediaDeviceId::new("1"), name: "Headset".into() }]),
                ..Default::default()
            }),
            serial: Cell::new(0),
            muted_by_deafen: Cell::new(false),
            past: RefCell::default(),
        }
    }
    pub fn animate(&self, n: usize) {
        if n == 5
            && flag("queda-total")
            && let Some(c) = self.call.take()
        {
            self.publish_call();
            self.emit(Event::CallFailed {
                room: c.room,
                failure: Failure::new(FailureKind::ConnectionLost, "demo"),
            });
        }
        if n == 6 && (flag("publicar") || flag("retomar") || flag("perder")) {
            self.change_call(|c| {
                c.phase = CallPhase::Connected;
                if flag("perder") {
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
        if flag("queda-rede") && n == 5 {
            self.emit(Event::Connection(Connection::Offline))
        }
        if flag("voltar-rede") && n == 5 || flag("queda-rede") && n == 9 {
            self.emit(Event::Connection(Connection::Online))
        }
        if flag("reconectar") && matches!(n, 4..=7) {
            self.change_call(|c| {
                c.phase = match n {
                    7 => CallPhase::Connected,
                    5 => CallPhase::Connecting,
                    _ => CallPhase::Reconnecting,
                };
                Arc::make_mut(&mut c.participants)[0].microphone = Some(n == 7);
            })
        }
        if flag("miniaturas") && self.call.borrow().is_some() {
            let _ = self.handle(Command::RefreshShareSources);
        }
        if n == 3
            && (flag("recusou") || flag("expirou"))
            && let Some(c) = self.call.take()
        {
            self.publish_call();
            self.history(c.room.clone(), |items| items.push(TimelineItem::NewMessages));
            self.emit(Event::CallNotAnswered {
                room: c.room,
                reason: if flag("recusou") { NotAnswered::Declined } else { NotAnswered::TimedOut },
            });
        }
        if n == 6 && flag("atendeu") {
            self.change_call(|c| {
                c.phase = CallPhase::Connected;
                c.participants = call(c.room.clone()).participants[..2].into();
                Arc::make_mut(&mut c.participants)[1].share = None;
            });
        }
        if n == 3 && flag("fim") {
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
    fn joined(&self) {
        self.emit(Event::Session(SessionState::SignedIn(self.account.borrow().clone())));
        self.emit(Event::Connection(if flag("offline") || flag("voltar-rede") {
            Connection::Offline
        } else if flag("carregando") {
            Connection::Syncing
        } else {
            Connection::Online
        }));
        self.emit(Event::Security(security()));
        if !flag("vazio") && !flag("carregando") {
            self.refresh_rooms();
        }
    }
    pub fn boot(&self) {
        if flag("restaurando") {
            self.emit(Event::Session(SessionState::Restoring));
            return;
        }
        if flag("sessao") {
            self.emit(Event::Session(SessionState::SignedOut {
                reason: Some(Failure::new(FailureKind::Storage, "demo")),
            }));
            return;
        }
        if flag("entrada") || flag("navegador") {
            self.emit(Event::Session(SessionState::SignedOut { reason: None }));
            if flag("navegador") {
                self.browser()
            }
            return;
        }
        self.joined();
        if ["assistir", "chamada", "transmitindo", "falha", "recusou", "expirou", "sem-imagem", "atendeu"]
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
        if flag("recebida") {
            self.emit(Event::IncomingCall(Some(IncomingCall {
                room: RoomId::new(if flag("grupo") { "Café das seis" } else { "Bia Santos" }),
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
        if flag("verificar") {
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
    fn initial_channels(&self, community: &RoomId) -> Arc<[Category]> {
        let mut channels = Vec::new();
        for (name, kind, room_kind) in [
            ("geral", ChannelKind::Text, RoomKind::Text),
            ("avisos", ChannelKind::Announcements, RoomKind::Announcements),
            ("Sala de voz", ChannelKind::Voice, RoomKind::Voice),
        ] {
            if flag("parcial") && kind != ChannelKind::Voice {
                continue;
            }
            let mut r = room(name, room_kind);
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
            history: if flag("paginar") && items.len() < 16 { History::Idle } else { History::Complete },
            typing: Arc::default(),
            items: items.clone().into(),
        })))
    }
    fn post(&self, id: RoomId, body: Body, reply_to: Option<MessageId>) {
        self.serial.set(self.serial.get() + 1);
        if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|r| r.id == id) {
            let content = match &body {
                Body::Text(s) => PreviewContent::Text(s.clone()),
                Body::Voice { media, .. } => {
                    PreviewContent::Voice { duration_ms: media.duration_ms.unwrap_or_default() }
                }
                Body::Image(_) => PreviewContent::Image,
                Body::Video(_) => PreviewContent::Video,
                Body::File(v) => PreviewContent::File(v.file_name.clone()),
                _ => PreviewContent::Other,
            };
            Arc::make_mut(r).latest = Some(Preview {
                pending: flag("lento")
                    || flag("offline")
                    || flag("servidor")
                    || (flag("envio") && self.serial.get() == 1),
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
            m.body = body;
            m.reply_to = reply_to.map(|id| Reply {
                event: EventId::new(id.as_str()),
                id,
                sender: None,
                preview: None,
            });
            if flag("offline") || flag("servidor") {
                m.event = None;
                m.delivery = Delivery::Queued
            } else if flag("envio") && self.serial.get() == 1 {
                m.event = None;
                m.delivery = Delivery::Failed(Failure::new(FailureKind::ServerUnavailable, "demo"));
                self.delay(11000, Delayed::Delivery(id.clone(), m.id.clone(), 5));
            }
            if flag("lento") && !matches!(m.delivery, Delivery::Queued | Delivery::Failed(_)) {
                m.event = None;
                m.delivery = Delivery::Sending { progress_percent: None };
                for n in 1..=6 {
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
    fn results(&self, id: RoomId, q: Option<&str>) -> Outcome {
        let mut items = Vec::new();
        if let Some(list) = self.messages.borrow().get(&id) {
            for v in list.iter().rev() {
                if let TimelineItem::Message(m) = v
                    && let Body::Text(text) = &m.body
                    && let Some(event) = &m.event
                    && q.map_or(m.pinned, |q| text.to_lowercase().contains(&q.to_lowercase()))
                {
                    items.push(FoundMessage {
                        sender: m.sender.clone(),
                        timestamp_ms: m.timestamp_ms,
                        event: event.clone(),
                        content: PreviewContent::Text(text.clone()),
                    })
                }
            }
        }
        if q.is_some_and(|q| {
            "treino de sábado · curva do sol".contains(&q.to_lowercase()) || q.to_lowercase() == "sabado"
        }) {
            items.push(FoundMessage {
                sender: user(0),
                timestamp_ms: NOW - 24000000,
                event: EventId::new("old"),
                content: PreviewContent::Text("Treino de sábado · Curva do Sol".into()),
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
            LoadProfile(id) => {
                if let Some(m) = self.members.borrow().iter().find(|m| m.person.id == id) {
                    return Ok(Outcome::Profile(Profile {
                        person: m.person.clone(),
                        presence: m.presence,
                        verified: false,
                        ignored: false,
                        shared_rooms: self.rooms.borrow().iter().take(3).map(|r| r.id.clone()).collect(),
                    }));
                }
            }
            SetIgnored { user, ignored } => self.emit(Event::Ignored(
                self.members
                    .borrow()
                    .iter()
                    .filter(|m| ignored && m.person.id == user)
                    .map(|m| m.person.clone())
                    .collect(),
            )),
            MakeMessageLink { room, event } => {
                return Ok(Outcome::Link(format!("https://matrix.to/#/{room}/{event}").into()));
            }
            Report { .. } => {}
            Forward { from, to, message } => {
                let body = self.messages.borrow().get(&from).and_then(|list| {
                    list.iter().find_map(|i| match i {
                        TimelineItem::Message(m) if m.id == message => Some(m.body.clone()),
                        _ => None,
                    })
                });
                if let Some(body) = body {
                    for target in to {
                        self.post(target, body.clone(), None)
                    }
                }
            }
            FocusLatest(id) => self.history(id, |_| {}),
            LoadNewer(id) => self.history(id, |v| {
                if flag("ancora") {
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
                let mut m = message(0, 400, "Treino de sábado · Curva do Sol");
                m.event = Some(event.clone());
                self.emit(Event::Timeline(Arc::new(Timeline {
                    room,
                    focus: Some(event),
                    history: History::Complete,
                    newer: History::Idle,
                    items: if flag("ancora") {
                        older_page().into()
                    } else {
                        Arc::from([TimelineItem::Message(Arc::new(m))])
                    },
                    typing: Arc::default(),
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
            SearchMessages { from: None, .. } if flag("trechos") => {
                return Ok(Outcome::Messages(FoundMessages {
                    items: Arc::default(),
                    next: Some("mais".into()),
                }));
            }
            SearchMessages { room, query, .. } => return Ok(self.results(room, Some(&query))),
            LoadPinned(id) => return Ok(self.results(id, None)),
            SetRoomAvatar { ref room, image } if self.spaces.borrow().iter().any(|v| v.id == *room) => {
                if let Some(c) = self.spaces.borrow_mut().iter_mut().find(|v| v.id == *room) {
                    Arc::make_mut(c).avatar = image.map(|_| MediaId::new("game"))
                }
                self.refresh_rooms()
            }
            EnableEncryption(ref room)
            | SetRoomAvatar { ref room, .. }
            | SetHistoryAccess { ref room, .. }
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
            SignInWithPassword { .. } if flag("senha") => {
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
            RenameDevice { device, name } => {
                let mut s = security();
                if let Some(d) = Arc::make_mut(&mut s.devices).iter_mut().find(|v| v.id == device) {
                    d.name = name
                }
                self.emit(Event::Security(s))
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
                let mut s = security();
                s.recovery = RecoveryState::Enabled;
                self.emit(Event::Security(s))
            }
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
            StartDirect(user_id) => {
                if let Some(person) = (0..9).map(user).find(|p| p.id == user_id) {
                    let id = RoomId::new(person.name.clone());
                    if !self.rooms.borrow().iter().any(|r| r.id == id) {
                        let mut r = room(
                            &person.name,
                            RoomKind::Direct { with: person.clone(), presence: Presence::Online },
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
            CreateCommunity { name, avatar, with_default_channels, .. } => {
                let mut c = communities()[0].as_ref().clone();
                c.name = name.clone();
                c.avatar = avatar.map(|_| MediaId::new("game"));
                c.id = RoomId::new(name);
                let id = c.id.clone();
                c.categories = Arc::default();
                if with_default_channels {
                    if flag("canais-tardios") {
                        self.delay(3200, Delayed::Channels(id.clone()));
                    } else {
                        c.categories = self.initial_channels(&id);
                    }
                }
                self.spaces.borrow_mut().push(Arc::new(c));
                self.refresh_rooms();
                return Ok(Outcome::Community {
                    id,
                    missing: if flag("parcial") {
                        Arc::from(["geral".into(), "avisos".into()])
                    } else {
                        Arc::default()
                    },
                });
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
                let r = room(
                    &name,
                    match kind {
                        ChannelKind::Voice => RoomKind::Voice,
                        ChannelKind::Text => RoomKind::Text,
                        ChannelKind::Announcements => RoomKind::Announcements,
                    },
                );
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
                        restricted: access == Access::InviteOnly,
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
                if flag("erro") && self.serial.replace(1) == 0 {
                    return Err(Failure::new(FailureKind::ConnectionLost, "demo"));
                }
                self.history(id, |_| {})
            }
            SendText { room, text, reply_to, .. } => self.post(room, Body::Text(text), reply_to),
            SendFile { room, file, caption, reply_to } => {
                if flag("anexo") && self.serial.replace(1) == 0 {
                    return Err(Failure::new(FailureKind::FileTooLarge { limit_bytes: None }, "demo"));
                }
                let mut v = media("game", &file.file_name, &file.mime);
                v.size_bytes = Some(file.bytes.len() as u64);
                v.caption = caption;
                let body = if file.mime.starts_with("image/") { Body::Image(v) } else { Body::File(v) };
                self.post(room, body, reply_to)
            }
            SendVoice { room, recording, reply_to } => {
                let mut v = media("audio", "voz.wav", "audio/wav");
                v.duration_ms = Some(recording.duration_ms);
                self.post(room, Body::Voice { media: v, waveform: recording.waveform }, reply_to)
            }
            EditMessage { .. } if flag("edicao") && self.serial.replace(1) == 0 => {
                return Err(Failure::new(FailureKind::Offline, "demo"));
            }
            EditMessage { room, message, text, .. } => self.edit(room, message, |m| {
                m.body = Body::Text(text);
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
                if flag("300") {
                    eprintln!("media {id}")
                }
                if flag("midia") && id.as_str() == "game" && self.serial.replace(1) == 0 {
                    return Err(Failure::new(FailureKind::Offline, "demo"));
                }
                if let Some(n) = id.as_str().strip_prefix("member-").and_then(|s| s.parse::<usize>().ok()) {
                    return Ok(Outcome::Media(self.media.images[&(n % 9).to_string()].clone()));
                }
                return Ok(Outcome::Media(self.media.images.get(id.as_str()).cloned().unwrap_or_default()));
            }
            JoinCall { room, microphone, camera, .. } => {
                self.emit(Event::IncomingCall(None));
                if flag("outra-janela") {
                    self.emit(Event::Call(None));
                    self.emit(Event::CallFailed {
                        room,
                        failure: Failure::new(FailureKind::OpenedElsewhere, "demo"),
                    });
                    return Ok(Outcome::Done);
                }
                if flag("queda") && self.serial.replace(1) == 0 {
                    self.emit(Event::Call(None));
                    self.emit(Event::CallFailed {
                        room,
                        failure: Failure::new(FailureKind::ConnectionLost, "demo"),
                    });
                    return Err(Failure::new(FailureKind::ConnectionLost, "demo"));
                }
                let mut c = call(room);
                c.microphone = microphone;
                if flag("queda-total") && self.serial.replace(1) == 0 {
                    c.phase = CallPhase::Reconnecting;
                    c.share = ShareState::Interrupted;
                    c.problem = Some(Failure::new(FailureKind::ConnectionLost, "demo"));
                }
                if flag("sem-sfu") {
                    c.phase = CallPhase::Reconnecting;
                    c.problem = Some(Failure::new(FailureKind::ConnectionLost, "demo"))
                }
                if flag("duplicado") {
                    let people = Arc::make_mut(&mut c.participants);
                    people[2].person = user(0);
                    people[2].deafened = true;
                    people[3].connected = false;
                }
                if flag("conectando") {
                    c.phase = CallPhase::Connecting;
                    for v in Arc::make_mut(&mut c.participants) {
                        v.connected = false;
                        v.microphone = None
                    }
                }
                if flag("fone") {
                    let v = &mut Arc::make_mut(&mut c.participants)[1];
                    v.deafened = true;
                    v.microphone = Some(false);
                }
                if flag("servidor") {
                    c.phase = CallPhase::Reconnecting;
                    c.problem = Some(Failure::new(FailureKind::ServerUnavailable, "demo"))
                }
                if flag("outro") {
                    let p = &mut Arc::make_mut(&mut c.participants)[1];
                    p.person = user(4);
                    p.volume_percent = 0;
                }
                let me = &mut Arc::make_mut(&mut c.participants)[0];
                me.microphone = Some(microphone && !flag("lento") && !flag("microfone"));
                if flag("lento") && microphone && !flag("microfone") {
                    self.delay(1800, Delayed::Microphone(c.room.clone()));
                }
                me.camera = camera.then(|| TrackId::new("cam"));
                if flag("camera") {
                    c.problem = Some(Failure::new(FailureKind::CameraDenied, "demo"))
                }
                if flag("microfone") {
                    c.microphone = false;
                    c.problem = Some(Failure::new(FailureKind::MicrophoneDenied, "demo"))
                }
                if flag("negada") {
                    c.problem = Some(Failure::new(FailureKind::CaptureDenied, "demo"))
                }
                if flag("sem-imagem") {
                    me.camera = Some(TrackId::new("sem-imagem"));
                }
                if flag("recusou") || flag("expirou") || flag("atendeu") {
                    c.phase = CallPhase::Ringing;
                    c.room = RoomId::new("Bia Santos");
                    c.participants = c.participants[..1].into();
                } else if flag("direta") {
                    c.room = RoomId::new("Bia Santos");
                    c.participants = c.participants[..2].into();
                }
                if flag("falha") {
                    c.problem = Some(Failure::new(FailureKind::ShareSourceClosed, "demo"))
                }
                if flag("transmitindo") {
                    c.share = ShareState::On {
                        title: Some("Curva do Sol".into()),
                        preview: Some(TrackId::new("race")),
                        audio: ShareAudio::None,
                    }
                }
                if flag("iniciando") || flag("publicar") {
                    c.share = ShareState::Starting;
                }
                if flag("interrompida") || flag("retomar") || flag("perder") {
                    c.phase = CallPhase::Reconnecting;
                    c.share = ShareState::Interrupted;
                }
                if flag("sem-transmissao") {
                    c.problem = Some(Failure::new(FailureKind::ShareLost, "demo"));
                }
                if flag("mic-incerto") {
                    let peer = &mut Arc::make_mut(&mut c.participants)[2];
                    peer.microphone = None;
                    peer.speaking = false;
                }
                if c.phase == CallPhase::Reconnecting && !flag("retomar") && !flag("perder") {
                    for v in Arc::make_mut(&mut c.participants).iter_mut().skip(1) {
                        v.microphone = None;
                        v.speaking = false;
                    }
                }
                if flag("assistir") {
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
                if flag("miniaturas") {
                    self.serial.set(self.serial.get() + 1)
                }
                let sources = ["Curva do Sol", "Notas da partida", "Tela 1 · Principal", "Tela 2"]
                    .iter()
                    .enumerate()
                    .map(|(i, name)| ShareSource {
                        id: ShareSourceId::new(i.to_string()),
                        kind: if i < 2 { ShareSourceKind::Window } else { ShareSourceKind::Screen },
                        title: (*name).into(),
                        thumbnail: (i % 2 == 0 || (flag("miniaturas") && self.serial.get() % 2 == 1))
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
            MarkRead(id) => {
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
                if flag("envio")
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
            SetTyping { typing: true, .. } if flag("queda-rede") && self.serial.replace(1) == 0 => {
                return Err(Failure::new(FailureKind::ConnectionLost, "demo"));
            }
            CloseTimeline(_) | SetTyping { .. } | UnwatchMembers(_) => {}
        }
        Ok(Outcome::Done)
    }
}
impl Backend for Demo {
    fn video(&self) -> Rc<dyn VideoOutput> {
        self.media.clone()
    }
    fn send(&self, request: RequestId, command: Command) {
        if flag("sync-tardio")
            && let Command::Join(id) = &command
        {
            self.emit(Event::Finished { request, result: Ok(Outcome::Room(id.clone())) });
            self.delay(3200, Delayed::Sync(id.clone()));
            return;
        }
        if flag("lento") || flag("recusar") || flag("fila-lenta") {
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
                                m.body = Body::Text(text.clone());
                                m.change = Some(Change::Editing)
                            }
                            Command::DeleteMessage { .. } => m.change = Some(Change::Deleting),
                            _ => {}
                        }
                    });
                    if let Some(old) = old {
                        let room = room.clone();
                        self.delay(
                            if flag("fila-lenta") { 11500 } else { 3000 },
                            Delayed::Commit(request, command, room, old),
                        );
                        return;
                    }
                }
                _ => {}
            }
        }
        if flag("lento") {
            self.delay(3000, Delayed::Request(request, command))
        } else {
            self.execute(request, command)
        }
    }
}
impl Demo {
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
                Delayed::Channels(id) => {
                    if let Some(space) = self.spaces.borrow_mut().iter_mut().find(|c| c.id == id) {
                        Arc::make_mut(space).categories = self.initial_channels(&id);
                    }
                    self.refresh_rooms()
                }
                Delayed::Sync(id) => {
                    let _ = self.handle(Command::Join(id));
                }
                Delayed::Request(id, cmd) => self.execute(id, cmd),
                Delayed::Commit(id, cmd, room, old) => {
                    self.edit(room, old.id.clone(), |m| *m = old.as_ref().clone());
                    if flag("recusar") && !(flag("apagar") && matches!(cmd, Command::DeleteMessage { .. })) {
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
        if flag("falhar")
            && !matches!(
                command,
                Command::OpenTimeline(_)
                    | Command::CloseTimeline(_)
                    | Command::SetTyping { .. }
                    | Command::LoadMedia(_)
                    | Command::WatchMembers(_)
                    | Command::UnwatchMembers(_)
                    | Command::MarkRead(_)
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
        let late = flag("eco")
            && matches!(
                command,
                Command::SendText { .. }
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
        // A conclusão do comando pode chegar antes do próximo sync.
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
    // O link sozinho navega e não vira texto a enviar.
    cx.write_to_clipboard(ClipboardItem::new_string(
        "https://matrix.to/#/%21cafe%3Asalve.test/%24old?via=salve.test".into(),
    ));
    window.simulate_keystrokes("ctrl-v");
    window.run_until_parked();
    assert_eq!(backend.past.borrow().as_ref(), Some(&room_id));
    window.simulate_keystrokes("enter");
    window.run_until_parked();
    assert_eq!(backend.serial.get(), 2);
}
