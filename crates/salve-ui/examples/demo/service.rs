use super::*;

pub struct Demo {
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
}
impl Demo {
    pub fn new(tx: UnboundedSender<Event>) -> Self {
        Self {
            tx,
            media: Rc::new(Frames::new()),
            rooms: RefCell::new(rooms()),
            spaces: RefCell::new(communities()),
            messages: RefCell::default(),
            call: RefCell::default(),
            account: RefCell::new(account()),
            members: RefCell::new(members().to_vec()),
            devices: RefCell::new(MediaDevices {
                microphones: Arc::from([MediaDevice { id: MediaDeviceId::new("1"), name: "Headset".into() }]),
                ..Default::default()
            }),
            serial: Cell::new(0),
        }
    }
    pub fn animate(&self, n: usize) {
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
        self.emit(Event::Connection(if flag("offline") {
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
                room: RoomId::new("Bia Santos"),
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
        edit(items);
        self.emit(Event::Timeline(Arc::new(Timeline {
            room: id,
            history: History::Complete,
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
            Arc::make_mut(r).latest =
                Some(Preview { sender: Some(user(4)), mine: true, content, timestamp_ms: NOW });
        }
        self.refresh_rooms();
        self.history(id, |items| {
            let mut m = message(4, 0, "");
            m.id = MessageId::new(format!("post{}", self.serial.get()));
            m.body = body;
            m.reply_to = reply_to.map(|id| Reply { id, sender: None, preview: None });
            if flag("offline") {
                m.delivery = Delivery::Queued
            } else if flag("envio") && self.serial.get() == 1 {
                m.delivery = Delivery::Failed(Failure::new(FailureKind::ConnectionLost, "demo"));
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
    fn handle(&self, cmd: Command) -> Result<Outcome, Failure> {
        use Command::*;
        match cmd {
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
            CreateGroup { name, .. } | JoinByAddress(name) => {
                let r = room(&name, RoomKind::Group);
                let id = r.id.clone();
                self.rooms.borrow_mut().insert(0, Arc::new(r));
                self.refresh_rooms();
                return Ok(Outcome::Room(id));
            }
            CreateCommunity { name, .. } => {
                let mut c = communities()[0].as_ref().clone();
                c.name = name.clone();
                c.id = RoomId::new(name);
                let id = c.id.clone();
                self.spaces.borrow_mut().push(Arc::new(c));
                self.refresh_rooms();
                return Ok(Outcome::Room(id));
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
            UpdateRoom { room, name, topic, .. } => {
                if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|v| v.id == room) {
                    let r = Arc::make_mut(r);
                    if topic.is_some() {
                        r.topic = topic;
                    }
                    if let Some(name) = name {
                        r.name = name
                    }
                }
                self.refresh_rooms()
            }
            SetMuted { room, muted } => {
                if let Some(r) = self.rooms.borrow_mut().iter_mut().find(|v| v.id == room) {
                    Arc::make_mut(r).muted = muted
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
            SendText { room, text, reply_to } => self.post(room, Body::Text(text), reply_to),
            SendFile { room, caption, reply_to, .. } => {
                if flag("anexo") && self.serial.replace(1) == 0 {
                    return Err(Failure::new(FailureKind::FileTooLarge { limit_bytes: None }, "demo"));
                }
                let mut v = media("game", "Curva.png", "image/png");
                v.caption = caption;
                self.post(room, Body::Image(v), reply_to)
            }
            SendVoice { room, recording, reply_to } => {
                let mut v = media("audio", "voz.wav", "audio/wav");
                v.duration_ms = Some(recording.duration_ms);
                self.post(room, Body::Voice { media: v, waveform: recording.waveform }, reply_to)
            }
            EditMessage { .. } if flag("edicao") && self.serial.replace(1) == 0 => {
                return Err(Failure::new(FailureKind::Offline, "demo"));
            }
            EditMessage { room, message, text } => self.edit(room, message, |m| {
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
                    if r.mine { r.count += 1 } else { r.count -= 1 }
                } else {
                    v.push(Reaction { key, count: 1, mine: true })
                }
                v.retain(|r| r.count > 0);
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
                let mut c = call(room);
                let me = &mut Arc::make_mut(&mut c.participants)[0];
                me.microphone = microphone;
                me.camera = camera.then(|| TrackId::new("cam"));
                if flag("camera") {
                    c.problem = Some(Failure::new(FailureKind::CameraDenied, "demo"))
                }
                if flag("microfone") {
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
            SetMicrophone(on) => self.change_call(|c| Arc::make_mut(&mut c.participants)[0].microphone = on),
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
                    if v.person.id == user {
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
            RetrySend { room, message } => self.edit(room, message, |m| m.delivery = Delivery::Sent),
            DiscardFailed { room, message } => self.history(room, |items| {
                items.retain(|i| !matches!(i,TimelineItem::Message(m) if m.id==message))
            }),
            CloseTimeline(_) | SetTyping { .. } | UnwatchMembers(_) | SetDeafened(_) | LoadOlder(_) => {}
        }
        Ok(Outcome::Done)
    }
}
impl Backend for Demo {
    fn video(&self) -> Rc<dyn VideoOutput> {
        self.media.clone()
    }
    fn send(&self, request: RequestId, command: Command) {
        let channel = matches!(command, Command::CreateChannel { .. });
        let result = self.handle(command);
        self.emit(Event::Finished { request, result });
        // A conclusão do comando pode chegar antes do próximo sync.
        if channel {
            self.refresh_rooms();
        }
    }
}

#[cfg(all(test, feature = "driver", not(target_arch = "wasm32")))]
#[test]
fn pasting_an_image_keeps_it_local_until_enter() {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{ClipboardItem, Image, ImageFormat, TestAppContext, VisualTestContext};
    let cx = TestAppContext::single();
    let (tx, events) = unbounded();
    let backend = Rc::new(Demo::new(tx));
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
    assert_eq!(backend.serial.get(), 0);
    window.update(|w, app| {
        w.render_frame(app);
        assert!(w.try_find("upload-preview").is_some());
    });
    window.simulate_keystrokes("enter");
    window.run_until_parked();
    assert_eq!(backend.serial.get(), 1);
    window.update(|w, app| {
        w.render_frame(app);
        assert!(w.try_find("upload-preview").is_none());
    });
    let messages = backend.messages.borrow();
    assert!(messages.values().any(
        |items| matches!(items.last(),Some(TimelineItem::Message(m)) if matches!(m.body, Body::Image(_)))
    ));
}
