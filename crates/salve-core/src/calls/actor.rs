//! The call loop owns all state transitions. Network tasks report back via [`Done`].

use super::devices::Selected;
use super::{
    Msg, Sharing, Signal,
    keys::{self, MediaKey},
    membership::{self, Announcement, Member, Own, Restart, now_ms},
    ring::{self, Ring},
    state::{ARRIVAL_MS, Active, Link, Reply, Retry, Track, default_volume},
    transport::{self, Cache, Token},
};
use crate::{
    CallEngineHandle, CallSetup, SecretStore,
    error::{self, Result},
    rooms,
    session::Session,
};
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender};
use futures_util::{
    FutureExt, StreamExt,
    future::{LocalBoxFuture, join},
    lock::Mutex,
    select,
    stream::FuturesUnordered,
};
use matrix_sdk::{
    RoomState,
    notification_settings::RoomNotificationMode,
    ruma::{OwnedDeviceId, OwnedEventId, OwnedRoomId, OwnedUserId, events::StateEventType},
    sleep::sleep,
    timeout::timeout,
};
use salve_api::{
    CallQuality, Command, Event, Failure, FailureKind, IncomingCall, NotAnswered, Outcome, Person, RoomId,
    ShareState, TrackId, UserId,
};
use salve_calls::{Connect, ConnectionId, EngineEvent, ParticipantId, TrackSource};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

/// A lost release or stalled UI must not leave the microphone open indefinitely.
const TALK_LIMIT_MS: i64 = 60_000;
const TICK: Duration = Duration::from_secs(1);
/// Bound the number of SFUs per call because other participants supply the list.
const MAX_LINKS: usize = 8;
/// Limit duplicate-identity disconnects if another session keeps using this device ID.
const MAX_DUPLICATES: u32 = 3;
const LEAVE_TIMEOUT: Duration = Duration::from_secs(5);
const KEY_RETRY_MS: i64 = 3_000;
const WRITE_RETRY_MS: i64 = 4_000;
const MAX_VOLUME: u16 = 200;
/// Time to wait for a key before each exchange retry.
const MISSING_RETRY_MS: [i64; 2] = [5_000, 20_000];

/// Task result. Discard stale results by checking the call `generation`.
pub(super) enum Done {
    Looked { generation: u64, result: Result<Box<Lookup>> },
    Prepared { generation: u64, result: Result<(String, Token)> },
    Token { generation: u64, service: String, result: Result<Token> },
    Written { generation: u64, result: Result<()> },
    Restarted { generation: u64, id: String, sent_ms: i64, outcome: Restart },
    Keys { generation: u64, index: u8, delivered: Vec<(String, i64)> },
}

type Job = LocalBoxFuture<'static, Option<Done>>;

struct Actor {
    engine: CallEngineHandle,
    events: UnboundedSender<Event>,
    session: Option<Rc<Session>>,
    call: Option<Active>,
    ringing: Option<Ring>,
    /// Pending room lookup. Keep outside `call` so leaving or switching rooms can proceed immediately.
    pending: Option<Pending>,
    secrets: Arc<dyn SecretStore>,
    devices: Selected,
    cache: Cache,
    /// Retain user volume settings across calls.
    volumes: HashMap<OwnedUserId, u16>,
    jobs: FuturesUnordered<Job>,
    /// Rooms joined or cleaned up during this run. Any other membership for this device survived a previous
    /// crash.
    entered: HashSet<OwnedRoomId>,
    sharing: Sharing,
    /// Keep pending leaves separate from `jobs` so sign-out can finish them.
    departures: FuturesUnordered<LocalBoxFuture<'static, ()>>,
    /// Serialize membership writes so the leave never overtakes the join.
    writes: Rc<Mutex<()>>,
    generation: u64,
}

struct Pending {
    generation: u64,
    room: RoomId,
    ring: bool,
    microphone: bool,
    camera: bool,
    /// Repeated clicks share the existing lookup.
    replies: Vec<Reply>,
}

/// Room details needed to start a call.
pub(super) struct Lookup {
    session: Rc<Session>,
    room: matrix_sdk::Room,
    user: OwnedUserId,
    device: OwnedDeviceId,
    encrypted: bool,
    direct: bool,
    me: Person,
}

pub(super) async fn run(
    setup: CallSetup,
    secrets: Arc<dyn SecretStore>,
    events: UnboundedSender<Event>,
    sharing: Sharing,
    mut inbox: UnboundedReceiver<Msg>,
    mut signals: UnboundedReceiver<Signal>,
) {
    let CallSetup { engine, events: mut engine_events } = setup;
    let devices = Selected::load(&*secrets);
    devices.apply(&engine);
    let mut actor = Actor {
        engine,
        pending: None,
        secrets,
        devices,
        events,
        cache: Cache::default(),
        session: None,
        call: None,
        ringing: None,
        volumes: HashMap::new(),
        jobs: FuturesUnordered::new(),
        entered: HashSet::new(),
        sharing,
        departures: FuturesUnordered::new(),
        writes: Rc::default(),
        generation: 0,
    };
    let mut tick = Box::pin(sleep(TICK).fuse());
    loop {
        select! {
            message = inbox.next() => match message {
                Some(message) => actor.message(message).await,
                None => return,
            },
            signal = signals.select_next_some() => actor.signal(signal).await,
            event = engine_events.next() => {
                if let Some(event) = event {
                    actor.engine_event(event);
                }
            }
            done = actor.jobs.select_next_some() => {
                if let Some(done) = done {
                    actor.done(done).await;
                }
            }
            () = actor.departures.select_next_some() => {}
            () = tick => {
                tick = Box::pin(sleep(TICK).fuse());
                actor.tick().await;
            }
        }
        actor.settle();
        actor.publish();
    }
}

fn not_in_call() -> Failure {
    Failure::new(FailureKind::NotFound, "No call in progress")
}

impl Actor {
    fn emit(&self, event: Event) {
        let _ = self.events.unbounded_send(event);
    }

    /// Open the requested devices as soon as both the connection and membership are ready.
    fn settle(&mut self) {
        let now = now_ms();
        let Some(call) = &mut self.call else { return };
        if let Some(until) = call.talk_until
            && (until <= now || call.phase() != salve_api::CallPhase::Connected)
        {
            release_talk(call, &self.engine);
        }
        if call.connected_at_ms.is_none() && call.connected(now) {
            call.connected_at_ms = Some(now);
            open_captures(call, &self.engine);
        }
    }

    /// Publish the call snapshot on change.
    fn publish(&mut self) {
        let (Some(call), Some(session)) = (&mut self.call, &self.session) else {
            return self.share_with_rooms(None);
        };
        let (Some(user), Some(device)) = (session.client.user_id(), session.client.device_id()) else {
            return;
        };
        let snapshot = call.snapshot((&user.to_owned(), device.as_str()), &self.volumes);
        if call.published.as_deref() == Some(&snapshot) {
            return;
        }
        let snapshot = Arc::new(snapshot);
        call.published = Some(Arc::clone(&snapshot));
        let _ = self.events.unbounded_send(Event::Call(Some(Arc::clone(&snapshot))));
        let mut users = HashMap::new();
        for participant in snapshot.participants.iter() {
            let on = if participant.me {
                matches!(snapshot.share, ShareState::On { .. })
            } else {
                participant.share.is_some()
            };
            *users.entry(participant.person.id.clone()).or_default() |= on;
        }
        self.share_with_rooms(Some((snapshot.room.clone(), users)));
    }

    fn share_with_rooms(&mut self, now: Option<(RoomId, HashMap<UserId, bool>)>) {
        let mut sharing = self.sharing.borrow_mut();
        if *sharing == now {
            return;
        }
        let changed = [sharing.as_ref(), now.as_ref()];
        if let Some(session) = &self.session {
            for (room, _) in changed.into_iter().flatten() {
                if let Ok(room) = OwnedRoomId::try_from(room.as_str()) {
                    let _ = session.rooms_dirty.unbounded_send(Some(room));
                }
            }
        }
        *sharing = now;
    }

    async fn message(&mut self, message: Msg) {
        match message {
            Msg::Command(command, reply) => self.command(command, reply).await,
            Msg::Attach(session) => {
                let rooms = session.client.joined_rooms();
                // Prefetch provider details needed for the first call.
                let (client, cache) = (session.client.clone(), Rc::clone(&self.cache));
                self.jobs.push(Box::pin(async move {
                    if transport::discover(&client, &cache).await.is_ok()
                        && let Err(failure) = transport::openid(&client, &cache).await
                    {
                        log::debug!("Could not prefetch token: {failure}");
                    }
                    None
                }));
                self.session = Some(session);
                for room in rooms.into_iter().filter(|room| room.has_active_room_call()) {
                    self.sweep(&room).await;
                }
            }
            Msg::Detach(done) => {
                self.cancel_pending();
                self.stop_ringing();
                self.hang_up();
                if timeout(self.drain_departures(), LEAVE_TIMEOUT).await.is_err() {
                    log::warn!("Call shutdown timed out");
                }
                self.departures.clear();
                self.jobs.clear();
                self.entered.clear();
                self.cache = Cache::default();
                self.session = None;
                let _ = done.send(());
            }
        }
    }

    /// Drain pending leaves. Keep polling other tasks because one may hold the membership write lock.
    async fn drain_departures(&mut self) {
        while !self.departures.is_empty() {
            select! {
                () = self.departures.select_next_some() => {}
                _ = self.jobs.select_next_some() => {}
            }
        }
    }

    async fn signal(&mut self, signal: Signal) {
        match signal {
            Signal::MembersChanged(room) => {
                if self.call.as_ref().is_some_and(|call| call.room.room_id() == room) {
                    self.reconcile().await;
                } else if let Some(room) =
                    self.session.as_ref().and_then(|session| session.client.get_room(&room))
                {
                    self.sweep(&room).await;
                }
                self.check_ringing().await;
            }
            Signal::Key(received) => self.received_key(received),
            Signal::Ring(ring) => self.ring(*ring).await,
            Signal::Declined { room, sender, notification } => {
                self.declined(&room, &sender, notification.as_ref());
            }
        }
    }

    async fn command(&mut self, command: Command, reply: Reply) {
        use Command as C;
        let result = match command {
            C::JoinCall { room, ring, microphone, camera } => {
                return self.join(room, ring, microphone, camera, reply);
            }
            C::LeaveCall => {
                self.cancel_pending();
                match self.leave() {
                    Some(leave) => self.departures.push(Box::pin(async move {
                        leave.await;
                        let _ = reply.send(Ok(Outcome::Done));
                    })),
                    None => {
                        let _ = reply.send(Ok(Outcome::Done));
                    }
                }
                return;
            }
            C::DeclineCall(room) => {
                self.decline(&room);
                Ok(())
            }
            // Remember preferences until connected. Only open a device when it can publish.
            C::SetMicrophoneProcessing(options) => {
                self.engine.set_microphone_processing(options);
                Ok(())
            }
            C::SetMicrophone(on) => {
                // A join may still be waiting for its focus and access token.
                // Apply mute there as well, before any device can be opened.
                if let Some(pending) = &mut self.pending {
                    pending.microphone = on;
                    if !on && let Some(call) = &mut self.call {
                        set_microphone(call, &self.engine, false);
                    }
                    Ok(())
                } else {
                    self.in_call(|call, engine| {
                        call.problem = None;
                        set_microphone(call, engine, on);
                    })
                }
            }
            C::PushToTalk { room, pressed } => {
                // A delayed release for a closed room is harmless.
                if let Some(call) = &mut self.call
                    && call.room.room_id().as_str() == room.as_str()
                {
                    if !pressed {
                        release_talk(call, &self.engine);
                    } else if call.talk_until.is_none()
                        && call.phase() == salve_api::CallPhase::Connected
                        && !call.deafened
                        && !call.microphone_wanted
                        && call.microphone == Some(false)
                    {
                        call.problem = None;
                        call.talk_until = Some(now_ms() + TALK_LIMIT_MS);
                        self.engine.set_microphone(true);
                    }
                }
                Ok(())
            }
            C::SetCamera(on) => self.in_call(|call, engine| {
                call.camera_wanted = on;
                call.video |= on;
                call.problem = None;
                if !on || call.live() {
                    engine.set_camera(on);
                }
            }),
            C::SetDeafened(deafened) => self.in_call(|call, engine| set_deafened(call, engine, deafened)),
            C::RefreshShareSources => {
                self.engine.refresh_share_sources();
                Ok(())
            }
            C::StartShare { source, audio } => self.in_call(|call, engine| {
                call.problem = None;
                engine.start_share(source.as_ref(), audio);
            }),
            C::StopShare => {
                self.engine.stop_share();
                Ok(())
            }
            C::Watch(track) => self.watch(track),
            C::StopWatching => {
                if let Some(call) = &mut self.call
                    && let Some(track) = call.watching.take()
                {
                    self.engine.set_watching(&track, false);
                }
                Ok(())
            }
            C::SetParticipantVolume { user, percent } => self.set_participant_volume(&user, percent),
            C::SetShareVolume { track, percent } => self.set_share_volume(&track, percent),
            C::RefreshMediaDevices => {
                self.engine.refresh_devices();
                Ok(())
            }
            C::SelectMicrophone(device) => {
                self.engine.select_microphone(device.as_ref());
                self.devices.microphone = device.map(|device| device.as_str().to_owned());
                self.devices.save(&*self.secrets);
                Ok(())
            }
            C::SelectSpeaker(device) => {
                self.engine.select_speaker(device.as_ref());
                self.devices.speaker = device.map(|device| device.as_str().to_owned());
                self.devices.save(&*self.secrets);
                Ok(())
            }
            C::SelectCamera(device) => {
                self.engine.select_camera(device.as_ref());
                self.devices.camera = device.map(|device| device.as_str().to_owned());
                self.devices.save(&*self.secrets);
                Ok(())
            }
            _ => Err(error::unexpected("Expected a call command")),
        };
        let _ = reply.send(result.map(|()| Outcome::Done));
    }

    fn in_call(&mut self, change: impl FnOnce(&mut Active, &CallEngineHandle)) -> Result<()> {
        let call = self.call.as_mut().ok_or_else(not_in_call)?;
        change(call, &self.engine);
        Ok(())
    }

    fn watch(&mut self, track: TrackId) -> Result<()> {
        let call = self.call.as_mut().ok_or_else(not_in_call)?;
        if call.tracks.get(&track).is_none_or(|found| found.source != TrackSource::Screen) {
            return Err(Failure::new(FailureKind::NotFound, "The stream has ended"));
        }
        if let Some(previous) = call.watching.replace(track.clone())
            && previous != track
        {
            self.engine.set_watching(&previous, false);
        }
        self.engine.set_watching(&track, true);
        Ok(())
    }

    fn set_participant_volume(&mut self, user: &UserId, percent: u16) -> Result<()> {
        let user = crate::manage::parse_user(user)?;
        // Clamp to the engine's maximum so the UI reflects actual volume.
        let percent = percent.min(MAX_VOLUME);
        if let Some(call) = &self.call {
            for member in call.members.iter().filter(|member| member.user == user) {
                self.engine.set_participant_volume(&ParticipantId(member.identity().into()), percent);
            }
        }
        self.volumes.insert(user, percent);
        Ok(())
    }

    fn set_share_volume(&mut self, track: &TrackId, percent: u16) -> Result<()> {
        let call = self.call.as_mut().ok_or_else(not_in_call)?;
        let identity = call.tracks.get(track).map(|found| found.identity.clone());
        let identity = identity.ok_or_else(|| error::not_found(track))?;
        let percent = percent.min(MAX_VOLUME);
        self.engine.set_share_volume(&ParticipantId(identity.as_str().into()), percent);
        call.share_volumes.insert(identity, percent);
        Ok(())
    }

    fn join(&mut self, room: RoomId, ring: bool, microphone: bool, camera: bool, reply: Reply) {
        let session = match &self.session {
            Some(session) => Rc::clone(session),
            None => {
                let failure = Failure::new(FailureKind::SessionExpired, "No account signed in");
                let _ = reply.send(Err(failure));
                return;
            }
        };
        // Already in this call. Update the requested settings.
        if let Some(call) = &mut self.call
            && call.room.room_id().as_str() == room.as_str()
        {
            set_microphone(call, &self.engine, microphone);
            call.camera_wanted = camera;
            if call.live() {
                self.engine.set_camera(camera);
            }
            self.cancel_pending();
            let _ = reply.send(Ok(Outcome::Done));
            return;
        }
        if let Some(pending) = &mut self.pending
            && pending.room == room
        {
            pending.microphone = microphone;
            pending.camera = camera;
            pending.replies.push(reply);
            return;
        }
        self.cancel_pending();
        self.generation += 1;
        let generation = self.generation;
        self.pending =
            Some(Pending { generation, room: room.clone(), ring, microphone, camera, replies: vec![reply] });
        self.jobs.push(Box::pin(async move {
            let result = lookup(session, room).await.map(Box::new);
            Some(Done::Looked { generation, result })
        }));
    }

    /// Cancel the pending join. Treat leaving or switching calls as intentional cancellation and finish
    /// successfully.
    fn cancel_pending(&mut self) {
        for reply in self.pending.take().into_iter().flat_map(|pending| pending.replies) {
            let _ = reply.send(Ok(Outcome::Done));
        }
    }

    /// When the lookup succeeds, end the previous call and begin the new one.
    async fn looked(&mut self, generation: u64, result: Result<Box<Lookup>>) {
        let Some(pending) = self.pending.take_if(|pending| pending.generation == generation) else { return };
        let started = result.and_then(|found| self.start(&pending, *found));
        match started {
            Ok(()) => {
                if let Some(call) = &mut self.call {
                    let mut replies = pending.replies.into_iter();
                    call.join_reply = replies.next();
                    // The initial request already covers repeated clicks.
                    for reply in replies {
                        let _ = reply.send(Ok(Outcome::Done));
                    }
                }
            }
            Err(failure) => {
                for reply in pending.replies {
                    let _ = reply.send(Err(failure.clone()));
                }
            }
        }
    }

    fn start(&mut self, pending: &Pending, found: Lookup) -> Result<()> {
        let &Pending { generation, ring, microphone, camera, .. } = pending;
        let Lookup { session, room, user, device, encrypted, direct, me } = found;
        let own = Own::new(session.client.clone(), room.clone(), camera)?;
        self.hang_up();
        self.entered.insert(room.room_id().to_owned());
        if self.ringing.as_ref().is_some_and(|ring| ring.room.room_id() == room.room_id()) {
            self.stop_ringing();
        }

        let identity = membership::identity(&user, device.as_str());
        let key = encrypted.then(|| MediaKey::generate(0, now_ms())).transpose()?;
        if let Some(key) = &key {
            self.engine.set_key(&ParticipantId(identity.as_str().into()), key.index, &key.bytes);
            self.engine.use_sender_key(key.index);
        }
        let call = Active {
            generation,
            room: room.clone(),
            direct,
            encrypted,
            video: camera,
            identity,
            ring,
            ringing_until: ring.then(|| now_ms() + ring::LIFETIME_MS),
            notification: Rc::default(),
            join_reply: None,
            announced: Announcement::new(own),
            writing: false,
            write_at: 0,
            write_failure: None,
            joined_ts: None,
            started_ms: now_ms(),
            lost_since: None,
            link_failure: None,
            missing: HashMap::new(),
            focus: None,
            links: Default::default(),
            sfus: HashMap::new(),
            duplicates: 0,
            present: HashMap::new(),
            arriving: HashMap::new(),
            deaf_peers: HashSet::new(),
            connected_at_ms: None,
            members: Vec::new(),
            people: HashMap::from([(user, me)]),
            had_peers: false,
            key,
            activate_key_at: None,
            delivered: HashMap::new(),
            sending_keys: false,
            keys_retry_at: 0,
            microphone: None,
            microphone_wanted: microphone,
            talk_until: None,
            deafened: false,
            muted_by_deafen: false,
            camera: None,
            camera_wanted: camera,
            share: ShareState::Off,
            watching: None,
            tracks: HashMap::new(),
            local_activity: None,
            speaking: HashSet::new(),
            share_volumes: HashMap::new(),
            quality: CallQuality::Unknown,
            problem: None,
            published: None,
        };
        let prepare = prepare(session.client.clone(), Rc::clone(&self.cache), room);
        let announced = Rc::clone(&call.announced);
        self.jobs.push(Box::pin(async move {
            // Schedule the delayed leave now since it needs no media token.
            let (result, ()) = join(prepare, membership::arm(&announced)).await;
            Some(Done::Prepared { generation, result })
        }));
        self.call = Some(call);
        Ok(())
    }

    /// End the call immediately. The returned future sends the leave to the provider.
    fn leave(&mut self) -> Option<impl Future<Output = ()> + 'static> {
        let mut call = self.call.take()?;
        call.announced.borrow_mut().left = true;
        if let Some(reply) = call.join_reply.take() {
            let _ = reply.send(Ok(Outcome::Done));
        }
        self.engine.leave();
        self.emit(Event::Call(None));
        let writes = Rc::clone(&self.writes);
        let announced = call.announced;
        Some(async move {
            let _order = writes.lock().await;
            membership::withdraw(&announced).await;
        })
    }

    /// End the current call without waiting for the provider to receive the leave.
    fn hang_up(&mut self) {
        if let Some(leave) = self.leave() {
            self.departures.push(Box::pin(leave));
        }
    }

    async fn done(&mut self, done: Done) {
        let done = match done {
            Done::Looked { generation, result } => return self.looked(generation, result).await,
            done => done,
        };
        let generation = match &done {
            Done::Looked { generation, .. }
            | Done::Prepared { generation, .. }
            | Done::Token { generation, .. }
            | Done::Written { generation, .. }
            | Done::Restarted { generation, .. }
            | Done::Keys { generation, .. } => *generation,
        };
        let Some(call) = self.call.as_mut().filter(|call| call.generation == generation) else { return };
        match done {
            // Handled above.
            Done::Looked { .. } => {}
            Done::Prepared { result: Ok((service, token)), .. } => {
                call.focus = Some(service.clone());
                call.announced.borrow_mut().own.focus = service.clone();
                call.started_ms = now_ms();
                call.links.insert(service.clone(), (Link::Connecting, Retry::default()));
                call.sfus.insert(service.clone(), transport::sfu_key(&token.url));
                // The SFU connection and the membership update can proceed independently.
                connect(&self.engine, service, token, true, call.encrypted);
                self.write(None);
                self.reconcile().await;
            }
            Done::Prepared { result: Err(failure), .. } => self.fail(failure),
            Done::Token { service, result, .. } => {
                let publish = call.focus.as_ref() == Some(&service);
                let encrypted = call.encrypted;
                if !call.links.contains_key(&service) {
                    return;
                }
                match result {
                    Ok(token) => {
                        let sfu = transport::sfu_key(&token.url);
                        let same: Vec<String> = call
                            .sfus
                            .iter()
                            .filter(|(other, known)| **other != service && **known == sfu)
                            .map(|(other, _)| other.clone())
                            .filter(|other| {
                                call.links.get(other).is_some_and(|(link, _)| *link != Link::Alias)
                            })
                            .collect();
                        call.sfus.insert(service.clone(), sfu);
                        // Keep the publishing connection and close the other endpoint.
                        if !publish && !same.is_empty() {
                            alias(call, &self.engine, &service);
                            return;
                        }
                        for other in &same {
                            alias(call, &self.engine, other);
                        }
                        if let Some((link, _)) = call.links.get_mut(&service) {
                            *link = Link::Connecting;
                        }
                        connect(&self.engine, service, token, publish, encrypted);
                    }
                    Err(failure) => {
                        let Some((link, retry)) = call.links.get_mut(&service) else { return };
                        log::warn!(error:? = failure; "Call authorization failed");
                        *link = Link::Waiting { at: now_ms() + retry.next_delay_ms() };
                        if publish {
                            call.link_failure = Some(failure.clone());
                            call.problem = Some(failure);
                        }
                    }
                }
            }
            Done::Written { result, .. } => self.written(result),
            Done::Restarted { id, sent_ms, outcome, .. } => {
                let gone = {
                    let mut announced = call.announced.borrow_mut();
                    let Some(lease) = announced.lease.as_mut().filter(|lease| lease.id == id) else { return };
                    lease.answered(sent_ms, outcome == Restart::Accepted);
                    if outcome == Restart::Gone {
                        announced.lease = None;
                    }
                    outcome == Restart::Gone
                };
                if gone {
                    self.reassert();
                }
            }
            Done::Keys { index, delivered, .. } => {
                call.sending_keys = false;
                for (identity, joined_ts) in delivered {
                    call.delivered.insert(identity, (joined_ts, index));
                }
            }
        }
    }

    /// Reconcile the call with the latest room state.
    async fn reconcile(&mut self) {
        let Some(session) = self.session.clone() else { return };
        let Some(room) = self.call.as_ref().map(|call| call.room.clone()) else { return };
        if room.state() != RoomState::Joined {
            return self.hang_up();
        }
        let mut members = match membership::read(&room).await {
            Ok(members) => members,
            Err(failure) => return log::warn!(error:? = failure; "Could not read call participants"),
        };
        // Remove anyone who left the room even if their call membership has yet to expire.
        let mut joined = Vec::with_capacity(members.len());
        for member in members.drain(..) {
            let known = room.get_member_no_sync(&member.user).await.ok().flatten();
            if known.is_none_or(|known| {
                *known.membership() == matrix_sdk::ruma::events::room::member::MembershipState::Join
            }) {
                joined.push(member);
            }
        }
        let mut new_people = Vec::new();
        if let Some(call) = &self.call {
            for member in &joined {
                if !call.people.contains_key(&member.user) {
                    new_people
                        .push((member.user.clone(), rooms::person(&session, &room, &member.user).await));
                }
            }
        }
        let Some(call) = self.call.as_mut() else { return };
        call.people.extend(new_people);
        let own = joined.iter().position(|member| member.identity() == call.identity);
        let own = own.map(|index| joined.remove(index));
        let vanished = own.is_none() && call.joined_ts.is_some();
        if let Some(own) = own {
            call.joined_ts = Some(own.joined_ts);
        }

        let instance = |member: &Member| (member.identity(), member.joined_ts);
        let before: BTreeSet<_> = call.members.iter().map(instance).collect();
        let after: BTreeSet<_> = joined.iter().map(instance).collect();
        let left = before.difference(&after).next().is_some();
        let arrived: Vec<String> = after.difference(&before).map(|(identity, _)| identity.clone()).collect();
        call.members = joined;
        // Treat members present before the local SFU connection as existing participants.
        if call.linked() {
            let until = now_ms() + ARRIVAL_MS;
            call.arriving.extend(arrived.iter().map(|identity| (identity.clone(), until)));
        }
        let me = session.client.user_id().map(ToOwned::to_owned);
        for member in &call.members {
            let identity = member.identity();
            if let Some(me) = &me
                && arrived.contains(&identity)
            {
                let default = default_volume(&member.user, me);
                let percent = self.volumes.get(&member.user).copied().unwrap_or(default);
                let participant = ParticipantId(identity.as_str().into());
                // Always set the volume. The engine may retain a value from an earlier join.
                self.engine.set_participant_volume(&participant, percent);
                if default != 100 && !call.share_volumes.contains_key(&identity) {
                    self.engine.set_share_volume(&participant, default);
                }
            }
        }
        // Forget only departed members. A missing key may be reported before its membership arrives.
        for (identity, _) in before.difference(&after) {
            if !after.iter().any(|(present, _)| present == identity) {
                call.missing.remove(identity);
            }
        }
        if !call.members.is_empty() {
            call.had_peers = true;
            call.ringing_until = None;
            call.ring = false;
        }
        let stale_key = call.key.is_some_and(|key| now_ms() - key.created_ms > keys::ROTATE_ON_JOIN_AFTER_MS);
        if left || (!arrived.is_empty() && stale_key) {
            self.rotate();
        }
        if vanished {
            self.reassert();
        }
        let Some(call) = self.call.as_ref() else { return };
        // End a direct call when the other person leaves.
        if call.direct && call.had_peers && call.members.is_empty() {
            return self.hang_up();
        }
        self.sync_links();
        self.send_keys();
    }

    fn rotate(&mut self) {
        let Some(call) = self.call.as_mut() else { return };
        let Some(old) = call.key else { return };
        match MediaKey::generate(old.index.wrapping_add(1), now_ms()) {
            Ok(key) => {
                let me = ParticipantId(call.identity.as_str().into());
                self.engine.set_key(&me, key.index, &key.bytes);
                call.key = Some(key);
                call.activate_key_at = Some(now_ms() + keys::ACTIVATION_DELAY_MS);
                call.keys_retry_at = 0;
            }
            Err(failure) => call.problem = Some(failure),
        }
    }

    fn send_keys(&mut self) {
        let (Some(call), Some(session)) = (self.call.as_mut(), &self.session) else { return };
        let Some(key) = call.key else { return };
        if call.sending_keys || now_ms() < call.keys_retry_at {
            return;
        }
        let pending: Vec<(OwnedUserId, OwnedDeviceId, i64)> = call
            .members
            .iter()
            .filter(|member| call.delivered.get(&member.identity()) != Some(&(member.joined_ts, key.index)))
            .map(|member| (member.user.clone(), member.device.clone(), member.joined_ts))
            .collect();
        if pending.is_empty() {
            return;
        }
        call.sending_keys = true;
        call.keys_retry_at = now_ms() + KEY_RETRY_MS;
        let client = session.client.clone();
        let room = call.room_id();
        let generation = call.generation;
        self.jobs.push(Box::pin(async move {
            let targets = pending.iter().map(|(user, device, _)| (user.clone(), device.clone())).collect();
            let sent = keys::send(&client, &room, key, targets).await;
            let delivered = pending
                .into_iter()
                .filter(|(user, device, _)| sent.iter().any(|(u, d)| u == user && d == device))
                .map(|(user, device, joined_ts)| (membership::identity(&user, device.as_str()), joined_ts))
                .collect();
            Some(Done::Keys { generation, index: key.index, delivered })
        }));
    }

    fn received_key(&mut self, received: keys::Received) {
        let Some(call) = &self.call else { return };
        if call.room.room_id().as_str() != received.room {
            return;
        }
        let identity = membership::identity(&received.user, received.device.as_str());
        if identity == call.identity {
            return;
        }
        let participant = ParticipantId(identity.into());
        for (index, key) in received.keys {
            self.engine.set_key(&participant, index, &key);
        }
    }

    /// Open missing connections and close unused ones.
    fn sync_links(&mut self) {
        let (Some(call), Some(session)) = (self.call.as_mut(), &self.session) else { return };
        let Some(focus) = call.focus.clone() else { return };
        // Only accept a participant's loopback URL when our own service is also local. Otherwise an
        // untrusted room member could redirect a token to an arbitrary local service.
        let local = transport::is_local(&focus);
        let mut wanted = vec![focus];
        for member in &call.members {
            if let Some(service) = membership::publishing_focus(member, &call.members)
                && transport::is_safe_url(service, "https", "http")
                && (local || !transport::is_local(service))
                && wanted.len() < MAX_LINKS
                && !wanted.iter().any(|known| known == service)
            {
                wanted.push(service.to_owned());
            }
        }
        let gone: Vec<String> =
            call.links.keys().filter(|service| !wanted.contains(service)).cloned().collect();
        // Recheck aliases when the preferred address disappears.
        if !gone.is_empty() {
            for (link, _) in call.links.values_mut().filter(|(link, _)| *link == Link::Alias) {
                *link = Link::Waiting { at: 0 };
            }
        }
        for service in gone {
            call.links.remove(&service);
            call.sfus.remove(&service);
            forget_present(call, |connection, _| connection == service);
            call.tracks.retain(|_, track| track.connection != service);
            self.engine.disconnect(&ConnectionId(service.into()));
        }
        if call.watching.as_ref().is_some_and(|track| !call.tracks.contains_key(track)) {
            call.watching = None;
        }
        let now = now_ms();
        for service in wanted {
            let (link, _) =
                call.links.entry(service.clone()).or_insert((Link::Waiting { at: 0 }, Retry::default()));
            if let Link::Waiting { at } = *link
                && at <= now
            {
                *link = Link::Fetching;
                let (client, cache) = (session.client.clone(), Rc::clone(&self.cache));
                let room = call.room.room_id().to_owned();
                let generation = call.generation;
                self.jobs.push(Box::pin(async move {
                    let result = transport::token(&client, &cache, &service, &room).await;
                    Some(Done::Token { generation, service, result })
                }));
            }
        }
    }

    /// Serialize membership writes. Return `false` if a write is already in progress.
    fn write(&mut self, joined_ts: Option<i64>) -> bool {
        let Some(call) = self.call.as_mut().filter(|call| call.focus.is_some() && !call.writing) else {
            return false;
        };
        call.writing = true;
        let (announced, generation) = (Rc::clone(&call.announced), call.generation);
        let writes = Rc::clone(&self.writes);
        self.jobs.push(Box::pin(async move {
            let _order = writes.lock().await;
            let result = membership::write(&announced, joined_ts).await;
            Some(Done::Written { generation, result })
        }));
        true
    }

    fn written(&mut self, result: Result<()>) {
        let Some(call) = self.call.as_mut() else { return };
        call.writing = false;
        match result {
            Ok(()) => {
                // The delayed leave fired in transit. Publish again on the next pass.
                if call.announced.borrow().published.is_none() {
                    return;
                }
                if call.problem.as_ref().is_some_and(|problem| Some(problem) == call.write_failure.as_ref()) {
                    call.problem = None;
                }
                call.write_failure = None;
                if let Some(reply) = call.join_reply.take() {
                    let _ = reply.send(Ok(Outcome::Done));
                }
                self.send_ring();
            }
            // A call requires the initial membership announcement.
            Err(failure) if call.join_reply.is_some() => self.fail(failure),
            Err(failure) => {
                log::warn!(error:? = failure; "Could not publish call membership");
                call.write_at = now_ms() + WRITE_RETRY_MS;
                // Suppress renewal errors while the previous membership remains valid.
                if call.announced.borrow().published.is_none() {
                    call.write_failure = Some(failure.clone());
                    call.problem = Some(failure);
                }
            }
        }
    }

    /// If the server no longer recognizes this membership, publish a fresh join. A delayed leave may have
    /// fired.
    fn reassert(&mut self) {
        let Some(call) = self.call.as_mut() else { return };
        let (own, lease) = {
            let mut announced = call.announced.borrow_mut();
            announced.published = None;
            (announced.own.clone(), announced.lease.take())
        };
        call.joined_ts = None;
        call.write_at = 0;
        // An outstanding leave could remove the new membership.
        if let Some(lease) = lease {
            self.jobs.push(Box::pin(async move {
                own.cancel(lease.id).await;
                None
            }));
        }
        self.write(None);
    }

    /// Postpone the delayed leave. Restarts are independent of one another and of membership writes.
    fn restart_leave(&mut self, now: i64) {
        let Some(call) = &self.call else { return };
        let (own, id) = {
            let mut announced = call.announced.borrow_mut();
            let Some(lease) = announced.lease.as_mut() else { return };
            if !lease.restart_due(now) {
                return;
            }
            let id = lease.id.clone();
            (announced.own.clone(), id)
        };
        let generation = call.generation;
        self.jobs.push(Box::pin(async move {
            let outcome = own.restart_delay(id.clone()).await;
            Some(Done::Restarted { generation, id, sent_ms: now, outcome })
        }));
    }

    async fn tick(&mut self) {
        self.check_ringing().await;
        if self.call.is_none() {
            return;
        }
        let now = now_ms();
        self.restart_leave(now);
        let Some(call) = self.call.as_mut() else { return };
        if call.gave_up(now) {
            let failure =
                call.link_failure.take().or_else(|| call.write_failure.take()).unwrap_or_else(|| {
                    Failure::new(FailureKind::ConnectionLost, "Could not connect to the call")
                });
            return self.fail(failure);
        }
        self.retry_keys(now);
        let Some(call) = self.call.as_mut() else { return };
        if call.activate_key_at.is_some_and(|at| at <= now)
            && let Some(key) = call.key
        {
            call.activate_key_at = None;
            self.engine.use_sender_key(key.index);
        }
        if call.ringing_until.is_some_and(|until| until <= now) {
            call.ringing_until = None;
            // No one answered the direct call.
            if call.direct && call.members.is_empty() {
                return self.not_answered(NotAnswered::TimedOut);
            }
        }
        // Publish a missing membership or renew one near expiration.
        let due =
            call.announced.borrow().published.as_ref().is_none_or(|published| published.renew_at <= now);
        if due && call.write_at <= now {
            let joined_ts = call.joined_ts;
            self.write(joined_ts);
        }
        // Memberships can expire without a corresponding event.
        self.reconcile().await;
    }

    fn engine_event(&mut self, event: EngineEvent) {
        match event {
            EngineEvent::SharePicker(picker) => return self.emit(Event::SharePicker(picker)),
            EngineEvent::Devices(devices) => return self.emit(Event::MediaDevices(devices)),
            _ => {}
        }
        let Some(call) = self.call.as_mut() else { return };
        match event {
            EngineEvent::Connected(connection) => {
                let service = &*connection.0;
                if let Some((link, retry)) = call.links.get_mut(service) {
                    *link = Link::Connected;
                    *retry = Retry::default();
                }
                if call.focus.as_deref() == Some(service) {
                    call.link_failure = None;
                    let lost = [FailureKind::ConnectionLost, FailureKind::ServerUnavailable];
                    if call.problem.as_ref().is_some_and(|problem| lost.contains(&problem.kind)) {
                        call.problem = None;
                    }
                    // The engine stops capture when the connection drops.
                    if call.connected_at_ms.is_some() {
                        open_captures(call, &self.engine);
                    }
                }
            }
            EngineEvent::Reconnecting(connection) => {
                if let Some((link, _)) = call.links.get_mut(&*connection.0) {
                    *link = Link::Reconnecting;
                }
            }
            EngineEvent::Reconnected(connection) => {
                if let Some((link, _)) = call.links.get_mut(&*connection.0) {
                    *link = Link::Connected;
                }
            }
            EngineEvent::Disconnected { connection, failure, duplicate } => {
                call.tracks.retain(|_, track| track.connection != *connection.0);
                if call.watching.as_ref().is_some_and(|track| !call.tracks.contains_key(track)) {
                    call.watching = None;
                }
                // A clean disconnect was requested locally.
                let Some(failure) = failure else { return };
                // The participants will announce themselves again when this device returns.
                forget_present(call, |other, _| other == &*connection.0);
                let publishing = call.focus.as_deref() == Some(&*connection.0);
                if let Some((link, retry)) = call.links.get_mut(&*connection.0) {
                    *link = Link::Waiting { at: now_ms() + retry.next_delay_ms() };
                }
                // Different URLs can lead to the same SFU even when the tokens give no indication. Close a
                // duplicate subscriber. Reconnecting the publisher will evict the other connection.
                if duplicate && !publishing {
                    alias(call, &self.engine, &connection.0);
                } else if duplicate {
                    call.duplicates += 1;
                    let alone = !call.links.iter().any(|(service, (link, _))| {
                        **service != *connection.0
                            && matches!(link, Link::Connecting | Link::Connected | Link::Reconnecting)
                    });
                    if alone || call.duplicates >= MAX_DUPLICATES {
                        // Another window now owns the membership. Removing it would end that call.
                        call.announced.borrow_mut().sent = false;
                        return self.fail(Failure::new(
                            FailureKind::OpenedElsewhere,
                            "Duplicate identity at the SFU",
                        ));
                    }
                }
                if publishing {
                    // The engine stopped the microphone and camera and handles republishing the screen
                    // itself.
                    log::warn!(error:? = failure; "Call connection lost");
                    call.camera_wanted = false;
                    call.microphone = None;
                    call.local_activity = None;
                    call.link_failure = Some(failure.clone());
                    call.problem = Some(failure);
                }
            }
            EngineEvent::TrackPublished { connection, participant, track, source, muted, encrypted } => {
                // Ignore a late announcement from a connection no longer in this call.
                if !call.links.contains_key(&*connection.0) {
                    return;
                }
                if source == TrackSource::Screen && call.watching.as_ref() != Some(&track) {
                    // Subscribe to a new stream only when the user chooses to watch it.
                    self.engine.set_watching(&track, false);
                }
                let identity = participant.0.to_string();
                if source == TrackSource::ScreenAudio
                    && let Some(percent) = call.share_volumes.get(&identity)
                {
                    self.engine.set_share_volume(&participant, *percent);
                }
                // A track from another device on this account may precede its membership.
                let me = self.session.as_ref().and_then(|session| session.client.user_id());
                if let Some(me) = me
                    && identity.strip_prefix(me.as_str()).is_some_and(|rest| rest.starts_with(':'))
                    && identity != call.identity
                {
                    let percent = self.volumes.get(me).copied().unwrap_or(0);
                    self.engine.set_participant_volume(&participant, percent);
                    let percent = call.share_volumes.get(&identity).copied().unwrap_or(0);
                    self.engine.set_share_volume(&participant, percent);
                }
                if call.encrypted && !encrypted {
                    log::warn!("A participant is sending unencrypted media in an encrypted room");
                }
                let connection = connection.0.to_string();
                call.tracks
                    .insert(track, Track { connection, identity, source, muted, activity: None, encrypted });
            }
            EngineEvent::TrackUnpublished { track, .. } => {
                call.tracks.remove(&track);
                if call.watching.as_ref() == Some(&track) {
                    self.engine.set_watching(&track, false);
                    call.watching = None;
                }
            }
            EngineEvent::TrackMuted { track, muted, .. } => {
                if let Some(found) = call.tracks.get_mut(&track) {
                    found.muted = muted;
                }
            }
            EngineEvent::Speaking(speaking) => {
                call.speaking.clear();
                call.speaking.extend(speaking.iter().map(|one| Arc::clone(&one.0)));
            }
            EngineEvent::VoiceActivity { track: None, active } => {
                if call.microphone == Some(true) && (call.microphone_wanted || call.talk_until.is_some()) {
                    call.local_activity = active;
                }
            }
            EngineEvent::VoiceActivity { track: Some(id), active } => {
                if let Some(track) = call.tracks.get_mut(&id)
                    && track.source == TrackSource::Microphone
                {
                    track.activity = active;
                }
            }
            EngineEvent::Quality(quality) => call.quality = quality,
            EngineEvent::MissingKey(participant) => {
                let identity = participant.0.to_string();
                call.missing.entry(identity).or_default().since.get_or_insert_with(|| {
                    log::info!("Waiting for a participant media key");
                    now_ms()
                });
            }
            EngineEvent::KeyRecovered(participant) => {
                // Keep the retry count. On the Web even a wrong key triggers a receipt. Without a bound
                // this would renew membership indefinitely.
                if let Some(missing) = call.missing.get_mut(&*participant.0) {
                    missing.since = None;
                }
            }
            EngineEvent::Deafened { participant, deafened } => {
                if deafened {
                    call.deaf_peers.insert(participant.0.to_string());
                } else {
                    call.deaf_peers.remove(&*participant.0);
                }
            }
            EngineEvent::Microphone(on) => {
                if !on || call.microphone != Some(true) {
                    call.local_activity = None;
                }
                call.microphone = Some(on);
            }
            EngineEvent::Camera(track) => call.camera = track,
            EngineEvent::Share(share) => call.share = share,
            EngineEvent::Problem(failure) => {
                // Require explicit action before retrying denied capture.
                match failure.kind {
                    FailureKind::CameraDenied => call.camera_wanted = false,
                    FailureKind::MicrophoneDenied => {
                        call.microphone_wanted = false;
                        release_talk(call, &self.engine);
                        call.muted_by_deafen = false;
                    }
                    _ => {}
                }
                call.problem = Some(failure);
            }
            EngineEvent::ParticipantJoined { connection, participant } => {
                // Ignore a late update from a connection that already left this call.
                if call.links.contains_key(&*connection.0) {
                    let who = (connection.0.to_string(), participant.0.to_string());
                    call.present.entry(who).or_insert_with(now_ms);
                }
            }
            EngineEvent::ParticipantLeft { connection, participant } => {
                // On reconnect, the SDK removes and re-adds participants who are still connected.
                call.arriving.insert(participant.0.to_string(), now_ms() + ARRIVAL_MS);
                forget_present(call, |other, who| other == &*connection.0 && who == &*participant.0);
            }
            EngineEvent::SharePicker(_) | EngineEvent::Devices(_) => {}
        }
    }

    fn send_ring(&mut self) {
        let Some(call) = self.call.as_mut() else { return };
        if !std::mem::take(&mut call.ring) || !call.members.is_empty() {
            return;
        }
        let membership =
            call.announced.borrow().published.as_ref().map(|published| published.event_id.clone());
        let Some(membership) = membership else { return };
        let (room, video) = (call.room.clone(), call.video);
        call.ringing_until = Some(now_ms() + ring::LIFETIME_MS);
        let notification = Rc::clone(&call.notification);
        self.jobs.push(Box::pin(async move {
            ring::send(&room, &membership, video, now_ms(), &notification).await;
            None
        }));
    }

    async fn ring(&mut self, ring: Ring) {
        let Some(session) = self.session.clone() else { return };
        let Ok(me) = session.own_user() else { return };
        let room = ring.room.room_id();
        let in_call = self.call.as_ref().is_some_and(|call| call.room.room_id() == room);
        let muted = ring.room.cached_user_defined_notification_mode() == Some(RoomNotificationMode::Mute);
        if ring.from == me || ring.expires_ms <= now_ms() || in_call || muted {
            return;
        }
        if let Some(current) = &mut self.ringing {
            // For duplicate ring formats, prefer the one that supports declining.
            if current.room.room_id() == room && current.notification.is_none() {
                current.notification = ring.notification;
            }
            return;
        }
        let from = rooms::person(&session, &ring.room, &ring.from).await;
        let room = RoomId::new(room.as_str());
        self.emit(Event::IncomingCall(Some(IncomingCall { room, from, video: ring.video })));
        self.ringing = Some(ring);
        self.check_ringing().await;
    }

    /// Stop ringing after expiry, a pickup on another device or the end of the call.
    async fn check_ringing(&mut self) {
        let Some(ring) = &self.ringing else { return };
        let me = ring.room.own_user_id().to_owned();
        let expired = ring.expires_ms <= now_ms();
        // Allow a brief interval for membership events that arrive after the ring.
        let settled = now_ms() - ring.received_ms >= 5_000;
        let members = membership::read(&ring.room).await.unwrap_or_default();
        let answered = members.iter().any(|member| member.user == me);
        let over = settled && !members.iter().any(|member| member.user != me);
        if expired || answered || over {
            self.stop_ringing();
        }
    }

    fn stop_ringing(&mut self) {
        if self.ringing.take().is_some() {
            self.emit(Event::IncomingCall(None));
        }
    }

    fn decline(&mut self, room: &RoomId) {
        let Some(ring) = self.ringing.take_if(|ring| ring.room.room_id().as_str() == room.as_str()) else {
            return;
        };
        self.emit(Event::IncomingCall(None));
        if let Some(notification) = ring.notification {
            self.jobs.push(Box::pin(async move {
                ring::decline(&ring.room, &notification).await;
                None
            }));
        }
    }

    /// Only a rejection of the current ring can end the call. Ignore older events from history.
    fn declined(&mut self, room: &OwnedRoomId, sender: &OwnedUserId, notification: Option<&OwnedEventId>) {
        let Some(notification) = notification else { return };
        let mine = self.session.as_ref().is_some_and(|session| session.client.user_id() == Some(sender));
        // A different device on this account declined.
        if mine {
            if self.ringing.as_ref().is_some_and(|ring| {
                ring.room.room_id() == *room && ring.notification.as_ref() == Some(notification)
            }) {
                self.stop_ringing();
            }
            return;
        }
        let unanswered = self.call.as_ref().is_some_and(|call| {
            call.room.room_id() == *room
                && call.direct
                && call.members.is_empty()
                && call.notification.borrow().as_ref() == Some(notification)
        });
        if unanswered {
            self.not_answered(NotAnswered::Declined);
        }
    }

    /// Leave the call and report why.
    fn fail(&mut self, failure: Failure) {
        let Some(call) = &mut self.call else { return };
        let room = RoomId::new(call.room.room_id().as_str());
        // Fail any pending join as well.
        if let Some(reply) = call.join_reply.take() {
            let _ = reply.send(Err(failure.clone()));
        }
        log::warn!(error:? = failure; "Call ended with an error");
        self.hang_up();
        self.emit(Event::CallFailed { room, failure });
    }

    /// Resend our key to participants whose keys are missing and publish a fresh membership. This prompts
    /// clients including Element Call to resend their keys.
    fn retry_keys(&mut self, now: i64) {
        let Some(call) = self.call.as_mut() else { return };
        let mut due = false;
        for (identity, missing) in &mut call.missing {
            let Some(since) = missing.since else { continue };
            let wait = MISSING_RETRY_MS.get(missing.retries);
            if wait.is_some_and(|wait| now - since >= *wait) {
                missing.retries += 1;
                call.delivered.remove(identity);
                call.keys_retry_at = 0;
                due = true;
            }
        }
        if due
            && self.write(Some(now))
            && let Some(call) = self.call.as_mut()
        {
            call.joined_ts = Some(now);
        }
    }

    /// Remove a stale membership left by this device after a crash.
    async fn sweep(&mut self, room: &matrix_sdk::Room) {
        let Some(session) = &self.session else { return };
        let id = room.room_id();
        let pending = self.pending.as_ref().is_some_and(|pending| pending.room.as_str() == id.as_str());
        if pending || self.entered.contains(id) {
            return;
        }
        let client = session.client.clone();
        let members = membership::read(room).await.unwrap_or_default();
        let left_over = members.iter().any(|member| {
            client.user_id() == Some(&*member.user) && client.device_id() == Some(&*member.device)
        });
        if !left_over {
            return;
        }
        self.entered.insert(id.to_owned());
        let own = match Own::new(client, room.clone(), false) {
            Ok(own) => own,
            Err(failure) => return log::warn!(error:? = failure; "Could not remove stale call membership"),
        };
        log::info!("Removing stale call membership");
        let writes = Rc::clone(&self.writes);
        self.departures.push(Box::pin(async move {
            let _order = writes.lock().await;
            own.remove(None).await;
        }));
    }

    fn not_answered(&mut self, reason: NotAnswered) {
        let Some(room) = self.call.as_ref().map(|call| RoomId::new(call.room.room_id().as_str())) else {
            return;
        };
        self.hang_up();
        self.emit(Event::CallNotAnswered { room, reason });
    }
}

/// Drop departed members from presence and forget the audio state of participants who left every room.
fn forget_present(call: &mut Active, gone: impl Fn(&str, &str) -> bool) {
    let left: Vec<_> = call.present.extract_if(|(connection, who), _| gone(connection, who)).collect();
    for ((_, who), _) in left {
        if !call.present.keys().any(|(_, other)| *other == who) {
            call.deaf_peers.remove(&who);
        }
    }
}

/// Close a connection that resolves to an SFU already in use.
fn alias(call: &mut Active, engine: &CallEngineHandle, service: &str) {
    if let Some((link, _)) = call.links.get_mut(service) {
        log::info!("Reusing an existing media service under a different address");
        *link = Link::Alias;
    }
    call.tracks.retain(|_, track| track.connection != service);
    call.present.retain(|(connection, _), _| connection != service);
    if call.watching.as_ref().is_some_and(|track| !call.tracks.contains_key(track)) {
        call.watching = None;
    }
    engine.disconnect(&ConnectionId(service.into()));
}

fn open_captures(call: &mut Active, engine: &CallEngineHandle) {
    // The engine confirms microphone state in its response.
    call.local_activity = None;
    call.microphone = (!call.microphone_wanted).then_some(false);
    if call.microphone_wanted {
        engine.set_microphone(true);
    }
    if call.camera_wanted {
        engine.set_camera(true);
    }
}

/// Enabling the mic also undeafens. An explicit mute persists after undeafening.
fn release_talk(call: &mut Active, engine: &CallEngineHandle) {
    if call.talk_until.take().is_some() {
        call.local_activity = Some(false);
        engine.set_microphone(false);
    }
}

fn set_microphone(call: &mut Active, engine: &CallEngineHandle, on: bool) {
    call.talk_until = None;
    if on && call.deafened {
        call.deafened = false;
        engine.set_deafened(false);
    }
    call.muted_by_deafen = false;
    call.microphone_wanted = on;
    if !on {
        call.local_activity = Some(false);
    }
    // Record preferences until a connection can publish the requested device.
    if !on || call.live() {
        engine.set_microphone(on);
    }
}

/// Deafening temporarily mutes the mic. Restore only that temporary mute when undeafening.
fn set_deafened(call: &mut Active, engine: &CallEngineHandle, deafened: bool) {
    if call.deafened == deafened {
        return;
    }
    if deafened {
        release_talk(call, engine);
        let muted = call.microphone_wanted;
        if muted {
            set_microphone(call, engine, false);
        }
        call.muted_by_deafen = muted;
    } else if call.muted_by_deafen {
        // `set_microphone` already undeafens.
        return set_microphone(call, engine, true);
    }
    call.deafened = deafened;
    engine.set_deafened(deafened);
}

fn connect(engine: &CallEngineHandle, service: String, token: Token, publish: bool, encrypted: bool) {
    engine.connect(Connect {
        connection: ConnectionId(service.into()),
        url: token.url,
        token: token.jwt,
        publish,
        encrypted,
    });
}

/// Check whether this user can join and gather the room details needed for the call.
async fn lookup(session: Rc<Session>, room: RoomId) -> Result<Lookup> {
    let room = session.room(&room)?;
    if room.state() != RoomState::Joined || crate::notes::owned(&room) {
        return Err(Failure::new(FailureKind::PermissionDenied, "Calling is unavailable in this room"));
    }
    let user = session.own_user()?.to_owned();
    let device = session.client.device_id().ok_or_else(|| error::unexpected("Missing account device"))?;
    let device = device.to_owned();
    if !rooms::power_levels(&room).await.user_can_send_state(&user, StateEventType::CallMember) {
        return Err(Failure::new(
            FailureKind::PermissionDenied,
            "This account lacks permission to join calls",
        ));
    }
    let encrypted = room.latest_encryption_state().await.map_err(error::sdk)?.is_encrypted();
    let direct = rooms::direct_room(&session, &room);
    let me = rooms::person(&session, &room, &user).await;
    Ok(Lookup { session, room, user, device, encrypted, direct, me })
}

/// Choose an SFU and obtain a token before announcing membership. A media service failure should never
/// leave a phantom participant.
async fn prepare(
    client: matrix_sdk::Client,
    cache: Cache,
    room: matrix_sdk::Room,
) -> Result<(String, Token)> {
    let members = membership::read(&room).await?;
    let service = match membership::forced_focus(&members) {
        Some(service) => service.to_owned(),
        None => match transport::discover(&client, &cache).await {
            Ok(service) => service,
            // This account's provider has no service. Try one advertised by a participant.
            Err(failure) => members
                .first()
                .and_then(|oldest| membership::publishing_focus(oldest, &members))
                .map(str::to_owned)
                .ok_or(failure)?,
        },
    };
    let token = transport::token(&client, &cache, &service, room.room_id()).await?;
    Ok((service, token))
}
