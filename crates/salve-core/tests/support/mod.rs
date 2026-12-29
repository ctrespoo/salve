//! A test device communicates with the core entirely through `salve-api`.

// Each integration test uses a subset of these helpers.
#![allow(dead_code)]

use salve_api::*;
use salve_core::{Config, DpapiSecrets, OAuthRedirect};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Default)]
pub struct State {
    pub session: Option<SessionState>,
    pub connection: Option<Connection>,
    pub own_presence: Option<OwnPresence>,
    pub sharing: SocialSharing,
    pub signals: Arc<[ContactSignal]>,
    pub recognition: Option<(CommunityMember, Option<Arc<Recognition>>)>,
    pub rooms: Vec<Arc<Room>>,
    /// Keep every snapshot to check intermediate room states.
    pub room_history: Vec<Arc<[Arc<Room>]>>,
    pub communities: Vec<Arc<Community>>,
    pub community_history: Vec<Arc<[Arc<Community>]>>,
    pub timelines: HashMap<RoomId, Arc<Timeline>>,
    pub threads: HashMap<ThreadId, Arc<Timeline>>,
    /// Preserve the first completed page to catch a premature end-of-history signal.
    pub completed_threads: HashMap<ThreadId, Arc<Timeline>>,
    pub typing: HashMap<RoomId, Arc<[Person]>>,
    pub members: HashMap<RoomId, Arc<[Member]>>,
    pub security: Option<Security>,
    pub verification: Option<Verification>,
    pub notifications: Vec<Notification>,
    pub ignored: Vec<Person>,
    pub contacts: Vec<UserId>,
    finished: HashMap<RequestId, Vec<Result<Outcome, Failure>>>,
}

impl State {
    pub fn room(&self, id: &RoomId) -> Option<&Room> {
        self.rooms.iter().find(|room| room.id == *id).map(|room| &**room)
    }

    pub fn community(&self, id: &RoomId) -> Option<&Community> {
        self.communities.iter().find(|community| community.id == *id).map(|c| &**c)
    }

    pub fn channel(&self, community: &RoomId, name: &str) -> Option<&Channel> {
        self.community(community)?
            .categories
            .iter()
            .flat_map(|category| category.channels.iter())
            .find(|channel| &*channel.name == name)
    }

    pub fn messages(&self, room: &RoomId) -> impl Iterator<Item = &Message> {
        self.timelines.get(room).into_iter().flat_map(|timeline| {
            timeline.items.iter().filter_map(|item| match item {
                TimelineItem::Message(message) => Some(&**message),
                _ => None,
            })
        })
    }

    pub fn text(&self, room: &RoomId, body: &str) -> Option<Message> {
        self.messages(room)
            .find(|message| matches!(&message.body, Body::Text(text) if &**text == body))
            .cloned()
    }
}

pub struct Device {
    pub name: &'static str,
    pub state: State,
    connected: Connected,
    next: u64,
    shutdown: Option<salve_core::Shutdown>,
    _profile: DataDir,
}

impl Drop for Device {
    fn drop(&mut self) {
        if let Some(quit) = self.shutdown.take()
            && !quit.wait(Duration::from_secs(6))
        {
            eprintln!("{} timed out while closing the test profile", self.name);
        }
    }
}

/// Reopened devices share one profile. The last owner cleans up its own directory.
pub type DataDir = Rc<tempfile::TempDir>;

pub fn data_dir(tag: &str) -> DataDir {
    let dir = tempfile::Builder::new()
        .prefix(&format!("salve-e2e-{tag}-"))
        .tempdir()
        .expect("create a temporary Matrix profile");
    Rc::new(dir)
}

pub fn config(dir: &std::path::Path) -> Config {
    Config {
        app_name: "Salve (test)".into(),
        client_uri: "https://salve.example/".parse().expect("constant URL"),
        device_name: "Salve test".into(),
        data_dir: dir.join("stores"),
        secrets: Arc::new(DpapiSecrets::new(dir.join("secrets"))),
        redirect: OAuthRedirect::Loopback,
        privacy: Default::default(),
        calls: None,
    }
}

impl Device {
    pub fn start(name: &'static str, dir: &DataDir) -> Self {
        let (connected, shutdown) = salve_core::start_with_shutdown(config(dir.path()));
        Self {
            name,
            state: State::default(),
            connected,
            next: 0,
            shutdown: Some(shutdown),
            _profile: Rc::clone(dir),
        }
    }

    fn pump(&mut self) {
        while let Ok(event) = self.connected.events.try_recv() {
            let state = &mut self.state;
            match event {
                Event::Session(session) => state.session = Some(session),
                Event::OwnPresence(value) => state.own_presence = Some(value),
                Event::SocialSharing(value) => state.sharing = value,
                Event::ContactSignals(value) => state.signals = value,
                Event::Recognition { member, value } => state.recognition = Some((member, value)),
                Event::Connection(connection) => state.connection = Some(connection),
                Event::Security(security) => state.security = Some(security),
                Event::Verification(verification) => state.verification = verification,
                Event::Rooms(rooms) => {
                    state.rooms = rooms.to_vec();
                    state.room_history.push(rooms);
                }
                Event::Communities(communities) => {
                    state.communities = communities.to_vec();
                    state.community_history.push(communities);
                }
                Event::Members { room, members } => {
                    state.members.insert(room, members);
                }
                Event::Typing { room, people } => {
                    if people.is_empty() {
                        state.typing.remove(&room);
                    } else {
                        state.typing.insert(room, people);
                    }
                }
                Event::Thread { root, timeline } => {
                    let id = ThreadId { room: timeline.room.clone(), root };
                    if timeline.history == History::Complete {
                        state.completed_threads.entry(id.clone()).or_insert_with(|| Arc::clone(&timeline));
                    }
                    state.threads.insert(id, timeline);
                }
                Event::Timeline(timeline) => {
                    state.timelines.insert(timeline.room.clone(), timeline);
                }
                Event::Notify(notification) => state.notifications.push(notification),
                Event::Finished { request, result } => {
                    state.finished.entry(request).or_default().push(result);
                }
                Event::Contacts(users) => state.contacts = users.to_vec(),
                Event::Ignored(people) => state.ignored = people.to_vec(),
                Event::Call(_)
                | Event::CallFailed { .. }
                | Event::CallNotAnswered { .. }
                | Event::IncomingCall(_)
                | Event::SharePicker(_)
                | Event::MediaDevices(_) => {}
            }
        }
    }

    pub fn wait<T>(&mut self, what: &str, mut ready: impl FnMut(&State) -> Option<T>) -> T {
        let started = Instant::now();
        loop {
            self.pump();
            if let Some(value) = ready(&self.state) {
                return value;
            }
            assert!(
                started.elapsed() < TIMEOUT,
                "{} timed out waiting for {what}. Rooms={:?}\nCommunities={:?}",
                self.name,
                self.state.rooms.iter().map(|r| (&r.name, &r.kind)).collect::<Vec<_>>(),
                self.state.communities,
            );

            std::thread::sleep(Duration::from_millis(30));
        }
    }

    pub fn send(&mut self, command: Command) -> RequestId {
        self.next += 1;
        let request = RequestId(self.next);
        self.connected.backend.send(request, command);
        request
    }

    pub fn finished(&mut self, request: RequestId) -> bool {
        self.pump();
        self.state.finished.contains_key(&request)
    }

    pub fn result(&mut self, request: RequestId) -> Result<Outcome, Failure> {
        self.wait("Finished", |state| {
            state.finished.get(&request).and_then(|results| results.first().cloned())
        })
    }

    pub fn call(&mut self, command: Command) -> Result<Outcome, Failure> {
        let request = self.send(command);
        self.result(request)
    }

    pub fn ok(&mut self, command: Command) -> Outcome {
        let description = format!("{command:?}");
        match self.call(command) {
            Ok(outcome) => outcome,
            Err(failure) => panic!("{} failed {description} with {failure}", self.name),
        }
    }

    pub fn room(&mut self, command: Command) -> RoomId {
        match self.ok(command) {
            Outcome::Room(room) => room,
            Outcome::Community { id, missing } => {
                assert!(missing.is_empty(), "missing channels {missing:?}");
                id
            }
            other => panic!("expected a room, got {other:?}"),
        }
    }

    pub fn assert_one_reply_each(&mut self) {
        std::thread::sleep(Duration::from_millis(500));
        self.pump();
        for number in 1..=self.next {
            let replies = self.state.finished.get(&RequestId(number)).map_or(0, Vec::len);
            assert_eq!(replies, 1, "{} received {replies} responses to request {number}", self.name);
        }
    }

    pub fn signed_in(&mut self) -> Account {
        self.wait("account signed in", |state| match &state.session {
            Some(SessionState::SignedIn(account)) => Some(account.clone()),
            _ => None,
        })
    }

    pub fn online(&mut self) {
        self.wait("connection", |state| (state.connection == Some(Connection::Online)).then_some(()));
    }
}

pub const PASSWORD: &str = "Test-password-123";

pub fn server() -> Arc<str> {
    std::env::var("SALVE_E2E").expect("set SALVE_E2E=localhost:18008").into()
}

pub fn register(name: &'static str, user: &str) -> (Device, Account) {
    register_at(name, user, &data_dir(name))
}

pub fn register_at(name: &'static str, user: &str, dir: &DataDir) -> (Device, Account) {
    register_on(server(), name, user, dir)
}

/// Register through another server address, such as a local proxy.
pub fn register_on(server: Arc<str>, name: &'static str, user: &str, dir: &DataDir) -> (Device, Account) {
    let mut device = Device::start(name, dir);
    device.ok(Command::Register { server, user: user.into(), password: Secret::new(PASSWORD), token: None });
    let account = device.signed_in();
    device.online();
    (device, account)
}

/// Sign in to an existing account on a new device.
pub fn sign_in(name: &'static str, user: &str) -> (Device, Account) {
    let mut device = Device::start(name, &data_dir(name));
    device.ok(Command::SignInWithPassword {
        server: server(),
        user: user.into(),
        password: Secret::new(PASSWORD),
    });
    let account = device.signed_in();
    device.online();
    (device, account)
}

/// The guest accepts its invitation, then both wait for two members and open the timeline.
pub fn join_and_open(host: &mut Device, guest: &mut Device, room: &RoomId) {
    guest.wait("invitation", |state| state.room(room).map(|_| ()));
    guest.ok(Command::Join(room.clone()));
    for device in [guest, host] {
        device.wait("both joined", |state| (state.room(room)?.member_count == 2).then_some(()));
        device.ok(Command::OpenTimeline(room.clone()));
    }
}

pub fn png(width: u32, height: u32) -> Upload {
    let picture =
        image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 7]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut bytes, image::ImageFormat::Png).expect("in-memory PNG");
    Upload { file_name: "photo.png".into(), mime: "image/png".into(), bytes: bytes.into_inner().into() }
}

pub fn now_ms() -> i64 {
    i64::try_from(std::time::UNIX_EPOCH.elapsed().expect("clock").as_millis()).expect("time")
}

/// Channel names in the order the community lists them.
pub fn channel_names(device: &Device, community: &RoomId) -> Vec<String> {
    let community = device.state.community(community);
    let categories = community.into_iter().flat_map(|community| community.categories.iter());
    categories.flat_map(|category| category.channels.iter()).map(|c| c.name.to_string()).collect()
}

pub fn step(text: &str) {
    println!("== {text}");
}

pub fn say(device: &mut Device, room: &RoomId, text: &str) {
    let mentions = Mentions::default();
    device.ok(Command::SendText { room: room.clone(), text: text.into(), mentions, reply_to: None });
}

pub fn see(device: &mut Device, room: &RoomId, text: &str) -> Message {
    device.wait(&format!("message {text:?}"), |state| {
        state.text(room, text).filter(|message| message.event.is_some())
    })
}

/// A separate client for the same account talks to the server directly, as Element would.
pub struct Raw {
    pub token: String,
    pub user: String,
    sent: u32,
}

impl Raw {
    /// Provision a room before the first end-to-end encrypted device signs in.
    pub fn register(user: &str) -> Self {
        let body = json!({
            "username": user, "password": PASSWORD, "auth": {"type": "m.login.dummy"}
        });
        Self::from_login(request("POST", "/register", "", &body))
    }

    pub fn login(user: &str) -> Self {
        let body = json!({
            "type": "m.login.password",
            "identifier": { "type": "m.id.user", "user": user },
            "password": PASSWORD,
        });
        Self::from_login(request("POST", "/login", "", &body))
    }

    fn from_login(response: Value) -> Self {
        assert!(response.get("errcode").is_none(), "test account failed: {}", response["errcode"]);
        let token = response["access_token"].as_str().expect("token").to_owned();
        let user = response["user_id"].as_str().expect("user").to_owned();
        Self { token, user, sent: 0 }
    }

    pub fn create_room(&self, body: &Value) -> RoomId {
        let response = request("POST", "/createRoom", &self.token, body);
        RoomId::new(response["room_id"].as_str().expect("room"))
    }

    pub fn message(&mut self, room: &RoomId, content: Value) -> EventId {
        self.send(room, "m.room.message", content)
    }

    pub fn text(&mut self, room: &RoomId, body: &str) -> EventId {
        self.message(room, json!({ "msgtype": "m.text", "body": body }))
    }

    pub fn reaction(&mut self, room: &RoomId, event: &EventId, key: &str) {
        let relation = json!({ "rel_type": "m.annotation", "event_id": event.as_str(), "key": key });
        self.send(room, "m.reaction", json!({ "m.relates_to": relation }));
    }

    pub fn send(&mut self, room: &RoomId, kind: &str, content: Value) -> EventId {
        self.sent += 1;
        let stamp = std::time::UNIX_EPOCH.elapsed().expect("clock").as_nanos();
        let path = format!("/rooms/{}/send/{kind}/{stamp}{}", room.as_str(), self.sent);
        let response = request("PUT", &path, &self.token, &content);
        EventId::new(response["event_id"].as_str().expect("event"))
    }

    pub fn get(&self, path: &str) -> Value {
        request("GET", path, &self.token, &Value::Null)
    }

    pub fn get_v1(&self, path: &str) -> Value {
        request_at("v1", "GET", path, &self.token, &Value::Null)
    }

    pub fn account_data(&self, room: &RoomId, kind: &str, content: &Value) {
        let path = format!("/user/{}/rooms/{}/account_data/{kind}", self.user, room.as_str());
        request("PUT", &path, &self.token, content);
    }
}

pub fn request(method: &str, path: &str, token: &str, body: &Value) -> Value {
    request_at("v3", method, path, token, body)
}

fn request_at(version: &str, method: &str, path: &str, token: &str, body: &Value) -> Value {
    let url = format!("http://{}/_matrix/client/{version}{}", server(), path.replace('#', "%23"));
    let mut command = std::process::Command::new("curl");
    command.args(["-s", "-X", method, &url]);
    if !token.is_empty() {
        command.args(["-H", &format!("Authorization: Bearer {token}")]);
    }
    if !body.is_null() {
        command.args(["-d", &body.to_string()]);
    }
    let output = command.output().expect("curl");
    serde_json::from_slice(&output.stdout).expect("JSON from the server")
}
