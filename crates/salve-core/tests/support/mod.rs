//! Um "aparelho" de teste que fala com o núcleo só pelo contrato de `salve-api`.

use salve_api::*;
use salve_core::{Config, DefaultChannels, DpapiSecrets, OAuthRedirect};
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
    pub communities: Vec<Arc<Community>>,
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
                Event::Rooms(rooms) => state.rooms = rooms.to_vec(),
                Event::Communities(communities) => state.communities = communities.to_vec(),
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
