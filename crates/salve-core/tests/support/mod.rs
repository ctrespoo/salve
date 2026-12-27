//! Um "aparelho" de teste que fala com o núcleo só pelo contrato de `salve-api`.

// Cada arquivo de teste usa uma parte.
#![allow(dead_code)]

use salve_api::*;
use salve_core::{Config, DefaultChannels, DpapiSecrets, OAuthRedirect};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Default)]
pub struct State {
    pub session: Option<SessionState>,
    pub connection: Option<Connection>,
    pub rooms: Vec<Arc<Room>>,
    /// Todos os retratos de salas, para conferir o que apareceu no caminho.
    pub room_history: Vec<Arc<[Arc<Room>]>>,
    pub communities: Vec<Arc<Community>>,
    pub community_history: Vec<Arc<[Arc<Community>]>>,
    pub timelines: HashMap<RoomId, Arc<Timeline>>,
    pub members: HashMap<RoomId, Arc<[Member]>>,
    pub security: Option<Security>,
    pub verification: Option<Verification>,
    pub notifications: Vec<Notification>,
    pub ignored: Vec<Person>,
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
}

pub fn data_dir(tag: &str) -> PathBuf {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    std::env::temp_dir().join(format!("salve-e2e-{tag}-{stamp}"))
}

pub fn config(dir: &std::path::Path) -> Config {
    Config {
        app_name: "Salve (teste)".into(),
        client_uri: "https://salve.example/".parse().expect("URL fixa"),
        device_name: "Salve teste".into(),
        data_dir: dir.join("stores"),
        secrets: Arc::new(DpapiSecrets::new(dir.join("secrets"))),
        redirect: OAuthRedirect::Loopback,
        default_channels: DefaultChannels::default(),
        calls: None,
    }
}

impl Device {
    pub fn start(name: &'static str, dir: &std::path::Path) -> Self {
        let connected = salve_core::start(config(dir));
        Self { name, state: State::default(), connected, next: 0 }
    }

    fn pump(&mut self) {
        while let Ok(event) = self.connected.events.try_recv() {
            let state = &mut self.state;
            match event {
                Event::Session(session) => state.session = Some(session),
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
                Event::Timeline(timeline) => {
                    state.timelines.insert(timeline.room.clone(), timeline);
                }
                Event::Notify(notification) => state.notifications.push(notification),
                Event::Finished { request, result } => {
                    state.finished.entry(request).or_default().push(result);
                }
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
                "{}: esgotou o tempo esperando {what}; salas={:?}\ncomunidades={:?}",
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

    /// Se o pedido já foi respondido.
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
            Err(failure) => panic!("{}: {description} falhou: {failure}", self.name),
        }
    }

    pub fn room(&mut self, command: Command) -> RoomId {
        match self.ok(command) {
            Outcome::Room(room) => room,
            Outcome::Community { id, missing } => {
                assert!(missing.is_empty(), "canais que faltaram: {missing:?}");
                id
            }
            other => panic!("esperava uma sala, veio {other:?}"),
        }
    }

    /// Todo pedido recebeu exatamente um `Finished`.
    pub fn assert_one_reply_each(&mut self) {
        std::thread::sleep(Duration::from_millis(500));
        self.pump();
        for number in 1..=self.next {
            let replies = self.state.finished.get(&RequestId(number)).map_or(0, Vec::len);
            assert_eq!(replies, 1, "{}: pedido {number} com {replies} respostas", self.name);
        }
    }

    pub fn signed_in(&mut self) -> Account {
        self.wait("conta conectada", |state| match &state.session {
            Some(SessionState::SignedIn(account)) => Some(account.clone()),
            _ => None,
        })
    }

    pub fn online(&mut self) {
        self.wait("conexão", |state| (state.connection == Some(Connection::Online)).then_some(()));
    }
}

pub const PASSWORD: &str = "Senha-de-teste-123";

pub fn server() -> Arc<str> {
    std::env::var("SALVE_E2E").expect("defina SALVE_E2E=localhost:18008").into()
}

pub fn register(name: &'static str, user: &str) -> (Device, Account) {
    let mut device = Device::start(name, &data_dir(name));
    device.ok(Command::Register {
        server: server(),
        user: user.into(),
        password: Secret::new(PASSWORD),
        token: None,
    });
    let account = device.signed_in();
    device.online();
    (device, account)
}

pub fn step(text: &str) {
    println!("== {text}");
}

pub fn say(device: &mut Device, room: &RoomId, text: &str) {
    let mentions = Mentions::default();
    device.ok(Command::SendText { room: room.clone(), text: text.into(), mentions, reply_to: None });
}

pub fn see(device: &mut Device, room: &RoomId, text: &str) -> Message {
    device.wait(&format!("mensagem {text:?}"), |state| {
        state.text(room, text).filter(|message| message.event.is_some())
    })
}

/// Outro cliente da mesma conta, falando direto com o servidor, como o Element faria.
pub struct Raw {
    pub token: String,
    pub user: String,
    sent: u32,
}

impl Raw {
    pub fn login(user: &str) -> Self {
        let body = json!({
            "type": "m.login.password",
            "identifier": { "type": "m.id.user", "user": user },
            "password": PASSWORD,
        });
        let response = request("POST", "/login", "", &body);
        let token = response["access_token"].as_str().expect("token").to_owned();
        let user = response["user_id"].as_str().expect("usuário").to_owned();
        Self { token, user, sent: 0 }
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
        let stamp = std::time::UNIX_EPOCH.elapsed().expect("relógio").as_nanos();
        let path = format!("/rooms/{}/send/{kind}/{stamp}{}", room.as_str(), self.sent);
        let response = request("PUT", &path, &self.token, &content);
        EventId::new(response["event_id"].as_str().expect("evento"))
    }

    pub fn get(&self, path: &str) -> Value {
        request("GET", path, &self.token, &Value::Null)
    }

    pub fn account_data(&self, room: &RoomId, kind: &str, content: &Value) {
        let path = format!("/user/{}/rooms/{}/account_data/{kind}", self.user, room.as_str());
        request("PUT", &path, &self.token, content);
    }
}

pub fn request(method: &str, path: &str, token: &str, body: &Value) -> Value {
    let url = format!("http://{}/_matrix/client/v3{}", server(), path.replace('#', "%23"));
    let mut command = std::process::Command::new("curl");
    command.args(["-s", "-X", method, &url, "-H", &format!("Authorization: Bearer {token}")]);
    if !body.is_null() {
        command.args(["-d", &body.to_string()]);
    }
    let output = command.output().expect("curl");
    serde_json::from_slice(&output.stdout).expect("JSON do servidor")
}
