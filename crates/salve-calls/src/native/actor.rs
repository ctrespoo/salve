//! Own all engine state and process queued commands and events sequentially.

use super::{
    audio::{self, SharedMixer, Worker},
    camera,
    mixer::Kind,
    processing::{Processor, SharedApm},
    screen, video,
    voice::Meter,
};
use crate::{Connect, ConnectionId, EngineEvent, ParticipantId, STATE_TOPIC, TrackSource};
use futures_channel::mpsc;
use futures_util::StreamExt;
use libwebrtc::{
    audio_source::{AudioSourceOptions, RtcAudioSource, native::NativeAudioSource},
    audio_stream::native::NativeAudioStream,
    video_source::{RtcVideoSource, native::NativeVideoSource},
};
use livekit::{
    ConnectionState, DataPacket, DisconnectReason, Room, RoomError, RoomEvent, RoomOptions,
    e2ee::{
        E2eeOptions, EncryptionType,
        key_provider::{KeyDerivationAlgorithm, KeyProvider, KeyProviderOptions},
    },
    id::{ParticipantIdentity, TrackSid},
    options::{TrackPublishOptions, VideoCodec, VideoEncoding},
    participant::{ConnectionQuality, Participant},
    publication::{RemoteTrackPublication, TrackPublication},
    rtc_engine::EngineError,
    track::{LocalAudioTrack, LocalTrack, LocalVideoTrack, RemoteTrack, TrackSource as LiveKitSource},
    webrtc::{native::frame_cryptor::EncryptionState, rtp_parameters::DegradationPreference},
};
use livekit_signaling::SignalError;
use salve_api::{
    CallQuality, Failure, FailureKind, MediaDeviceId, MediaDevices, MicrophoneProcessing, ShareAudio,
    SharePicker, ShareSourceId, ShareState, TrackId,
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::{Arc, PoisonError},
    time::{Duration, Instant},
};
use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::JoinHandle,
};
use wasapi::Direction;

type Events = mpsc::UnboundedSender<EngineEvent>;
type Joined = Result<(Room, UnboundedReceiver<RoomEvent>), Failure>;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

pub(super) enum Msg {
    Connect(Connect),
    Disconnect(ConnectionId),
    Leave,
    SetKey(ParticipantId, u8, Vec<u8>),
    UseSenderKey(u8),
    Microphone(Option<audio::MicPermit>),
    Processing(MicrophoneProcessing),
    Camera(bool),
    Deafen(bool),
    RefreshShareSources,
    StartShare(Option<ShareSourceId>, ShareAudio),
    StopShare,
    Watch(TrackId, bool),
    ParticipantVolume(ParticipantId, u16),
    ShareVolume(ParticipantId, u16),
    RefreshDevices,
    SelectMicrophone(Option<MediaDeviceId>),
    SelectSpeaker(Option<MediaDeviceId>),
    SelectCamera(Option<MediaDeviceId>),
    Shutdown,
    // Internal updates from engine tasks and threads.
    Joined(ConnectionId, u64, Box<Joined>),
    Room(ConnectionId, u64, Box<RoomEvent>),
    CameraOpened(u64, Box<camera::Opened>),
    CameraLost(u64, Failure),
    ShareFrame(u64, NativeVideoSource, Arc<str>),
    ResumeShare,
    ShareEnded(u64, Failure),
    ShareAudioLost(u64, Failure),
    AudioLost(Direction, Failure),
    MicEvent(u64, audio::MicEvent),
    RemoteVoice(TrackId, u64, Option<bool>),
}

struct Task(JoinHandle<()>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

struct Link {
    generation: u64,
    publish: bool,
    encrypted: bool,
    room: Option<Room>,
    /// Room event forwarding, once joined.
    _forward: Option<Task>,
    /// Deafen state announcements sent after joining.
    state: Option<(UnboundedSender<DataPacket>, Task)>,
}

impl Link {
    /// Report this device's deafen state to everyone or a specific participant. Use `ask` to request a
    /// response.
    fn send_state(&self, deafened: bool, to: Option<ParticipantIdentity>, ask: bool) {
        let Some((queue, _)) = &self.state else { return };
        // The queue closes with its connection.
        let _ = queue.send(DataPacket {
            payload: if ask { vec![u8::from(deafened), 1] } else { vec![u8::from(deafened)] },
            topic: Some(STATE_TOPIC.to_owned()),
            reliable: true,
            destination_identities: to.into_iter().collect(),
        });
    }
}

struct Remote {
    connection: ConnectionId,
    participant: ParticipantId,
    source: TrackSource,
    publication: RemoteTrackPublication,
    receiving: Option<Task>,
    generation: u64,
}

struct Microphone {
    generation: u64,
    /// Drop this handle when muting to release the microphone device.
    capture: Option<Worker>,
    source: NativeAudioSource,
    track: Option<LocalAudioTrack>,
    device: Option<String>,
}

struct Camera {
    generation: u64,
    _capture: Worker,
    preview: camera::Preview,
    published: Option<TrackSid>,
}

struct Share {
    generation: u64,
    _capture: Worker,
    audio_capture: Option<Worker>,
    preview: camera::Preview,
    title: Arc<str>,
    target: Option<super::loopback::Target>,
    audio: ShareAudio,
    /// Keep sources across network drops to create replacement tracks.
    source: Option<NativeVideoSource>,
    sound_source: Option<NativeAudioSource>,
    /// The connection has dropped once. A failed recovery means the stream is lost.
    interrupted: bool,
    video: Option<TrackSid>,
    sound: Option<TrackSid>,
}

impl Share {
    /// Stop sharing audio for good. Clearing the target keeps a republication from capturing it again.
    fn end_audio(&mut self) {
        self.audio = ShareAudio::None;
        self.audio_capture = None;
        self.sound_source = None;
        self.target = None;
    }
}

/// When each audio direction was last restarted, so losing one device does not use up the other's retry.
#[derive(Default)]
struct Restarts {
    capture: Option<Instant>,
    render: Option<Instant>,
}

impl Restarts {
    /// Record a loss and report whether that direction is due another attempt.
    fn retry(&mut self, direction: Direction, now: Instant) -> bool {
        let last = match direction {
            Direction::Capture => &mut self.capture,
            Direction::Render => &mut self.render,
        };
        last.replace(now).is_none_or(|previous| now.duration_since(previous) > Duration::from_secs(3))
    }
}

struct Actor {
    inbox: UnboundedSender<Msg>,
    events: Events,
    frames: Arc<video::Frames>,
    keys: KeyProvider,
    key_index: u8,
    links: BTreeMap<ConnectionId, Link>,
    remotes: HashMap<TrackId, Remote>,
    watched: HashSet<ParticipantId>,
    speaking: BTreeMap<ConnectionId, Vec<ParticipantId>>,
    speaking_sent: BTreeSet<ParticipantId>,
    mixer: SharedMixer,
    apm: SharedApm,
    /// Playback for the call, present from the first joined connection until leaving. The worker is absent
    /// after its device failed. The id is the default output last seen.
    speaker: Option<(Option<Worker>, Option<String>)>,
    deafened: bool,
    microphone: Option<Microphone>,
    microphone_wanted: Option<audio::MicPermit>,
    camera: Option<Camera>,
    camera_wanted: bool,
    share: Option<Share>,
    selected_microphone: Option<MediaDeviceId>,
    selected_speaker: Option<MediaDeviceId>,
    selected_camera: Option<MediaDeviceId>,
    generation: u64,
    restarts: Restarts,
    closing: Vec<JoinHandle<()>>,
}

/// Match Element Call key provider parameters for Web interoperability.
fn key_provider() -> KeyProvider {
    KeyProvider::new(KeyProviderOptions {
        ratchet_window_size: 10,
        key_ring_size: 256,
        failure_tolerance: 10,
        key_derivation_algorithm: KeyDerivationAlgorithm::HKDF,
        ..Default::default()
    })
}

fn source_of(source: LiveKitSource) -> Option<TrackSource> {
    match source {
        LiveKitSource::Microphone => Some(TrackSource::Microphone),
        LiveKitSource::Camera => Some(TrackSource::Camera),
        LiveKitSource::Screenshare => Some(TrackSource::Screen),
        LiveKitSource::ScreenshareAudio => Some(TrackSource::ScreenAudio),
        LiveKitSource::Unknown => None,
    }
}

fn track_id(sid: &TrackSid) -> TrackId {
    TrackId::new(sid.as_str())
}

fn participant_id(identity: &ParticipantIdentity) -> ParticipantId {
    ParticipantId(identity.0.as_str().into())
}

fn unexpected(detail: impl std::fmt::Display) -> Failure {
    Failure::new(FailureKind::Unexpected, detail.to_string())
}

fn lost_connection(detail: impl std::fmt::Display) -> Failure {
    Failure::new(FailureKind::ConnectionLost, detail.to_string())
}

/// Report SFU rejections and server failures separately from loss of connectivity.
fn connect_failure(error: RoomError) -> Failure {
    let kind = match &error {
        RoomError::Engine(EngineError::Signal(
            SignalError::Client(..) | SignalError::Server(..) | SignalError::Handshake { .. },
        )) => FailureKind::ServerUnavailable,
        _ => FailureKind::ConnectionLost,
    };
    Failure::new(kind, error.to_string())
}

pub(super) fn run(
    mut inbox: UnboundedReceiver<Msg>,
    sender: UnboundedSender<Msg>,
    events: Events,
    frames: Arc<video::Frames>,
) {
    // LiveKit and Matrix supply different TLS providers. Select one before the first `wss://` connection to
    // avoid a rustls panic. Installation fails only if the process already chose one.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(4).enable_all().build() {
        Ok(runtime) => runtime,
        Err(error) => {
            let _ = events.unbounded_send(EngineEvent::Problem(unexpected(error)));
            return;
        }
    };
    runtime.block_on(async move {
        let mut actor = Actor::new(sender, events, frames);
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tokio::select! {
                message = inbox.recv() => match message {
                    Some(Msg::Shutdown) | None => break,
                    Some(message) => actor.handle(message).await,
                },
                _ = tick.tick() => actor.follow_default_devices(),
            }
        }
        actor.leave();
        for close in actor.closing.drain(..) {
            if tokio::time::timeout(Duration::from_secs(3), close).await.is_err() {
                log::warn!("Room shutdown timed out");
            }
        }
    });
}

impl Actor {
    fn new(inbox: UnboundedSender<Msg>, events: Events, frames: Arc<video::Frames>) -> Self {
        Self {
            inbox,
            events,
            frames,
            keys: key_provider(),
            key_index: 0,
            links: BTreeMap::new(),
            remotes: HashMap::new(),
            watched: HashSet::new(),
            speaking: BTreeMap::new(),
            speaking_sent: BTreeSet::new(),
            mixer: SharedMixer::default(),
            apm: Processor::shared(MicrophoneProcessing::default()),
            speaker: None,
            deafened: false,
            microphone: None,
            microphone_wanted: None,
            camera: None,
            camera_wanted: false,
            share: None,
            selected_microphone: None,
            selected_speaker: None,
            selected_camera: None,
            generation: 0,
            restarts: Restarts::default(),
            closing: Vec::new(),
        }
    }

    fn emit(&self, event: EngineEvent) {
        // The caller has dropped the engine and stopped reading events.
        let _ = self.events.unbounded_send(event);
    }

    fn problem(&self, failure: Failure) {
        log::warn!(error:? = failure; "Media engine reported a call failure");
        self.emit(EngineEvent::Problem(failure));
    }

    fn next_generation(&mut self) -> u64 {
        self.generation += 1;
        self.generation
    }

    /// Room where the local device publishes, once joined.
    fn publishing(&self) -> Option<&Room> {
        self.links.values().find(|link| link.publish).and_then(|link| link.room.as_ref())
    }

    async fn handle(&mut self, message: Msg) {
        match message {
            Msg::Connect(connect) => self.connect(connect),
            Msg::Disconnect(connection) => {
                if self.links.contains_key(&connection) {
                    self.drop_link(&connection, None, false);
                }
            }
            Msg::Leave => self.leave(),
            Msg::SetKey(participant, index, key) => {
                let identity = ParticipantIdentity(participant.0.to_string());
                if !self.keys.set_key(&identity, i32::from(index), key) {
                    self.problem(unexpected("Media key rejected"));
                }
            }
            Msg::UseSenderKey(index) => {
                self.key_index = index;
                self.apply_sender_key();
            }
            Msg::Microphone(permit) => self.set_microphone(permit).await,
            Msg::Processing(options) => Processor::configure(&self.apm, options),
            Msg::Camera(on) => self.set_camera(on).await,
            Msg::Deafen(deafened) => {
                self.mixer.lock().unwrap_or_else(PoisonError::into_inner).deafened = deafened;
                self.deafened = deafened;
                for link in self.links.values() {
                    link.send_state(deafened, None, false);
                }
            }
            Msg::RefreshShareSources => self.refresh_share_sources(),
            Msg::StartShare(source, audio) => self.start_share(source, audio).await,
            Msg::StopShare => self.stop_share().await,
            Msg::Watch(track, watching) => self.watch(&track, watching),
            Msg::ParticipantVolume(participant, percent) => {
                self.set_volume(participant, Kind::Voice, percent)
            }
            Msg::ShareVolume(participant, percent) => self.set_volume(participant, Kind::Share, percent),
            Msg::RefreshDevices => self.refresh_devices(),
            Msg::SelectMicrophone(device) => {
                self.selected_microphone = device;
                self.restart_microphone();
                self.refresh_devices();
            }
            Msg::SelectSpeaker(device) => {
                self.selected_speaker = device;
                if self.speaker.is_some() {
                    self.start_speaker();
                }
                self.refresh_devices();
            }
            Msg::SelectCamera(device) => {
                self.selected_camera = device;
                if self.camera.is_some() {
                    self.stop_camera().await;
                    self.start_camera();
                }
                self.refresh_devices();
            }
            Msg::Joined(connection, generation, result) => {
                self.joined(connection, generation, *result).await;
            }
            Msg::Room(connection, generation, event) => {
                if self.links.get(&connection).is_some_and(|link| link.generation == generation) {
                    self.room_event(connection, *event);
                }
            }
            Msg::CameraOpened(generation, result) => self.camera_opened(generation, *result).await,
            Msg::CameraLost(generation, failure) => {
                if self.camera.as_ref().is_some_and(|camera| camera.generation == generation) {
                    self.camera_wanted = false;
                    self.stop_camera().await;
                    self.problem(failure);
                }
            }
            Msg::ShareFrame(generation, source, title) => {
                if let Some(share) = &mut self.share
                    && share.generation == generation
                {
                    share.source = Some(source);
                    share.title = title;
                    self.publish_share().await;
                }
            }
            Msg::ResumeShare => self.publish_share().await,
            Msg::ShareEnded(generation, failure) => {
                if self.share.as_ref().is_some_and(|share| share.generation == generation) {
                    self.stop_share().await;
                    self.problem(failure);
                }
            }
            Msg::ShareAudioLost(generation, failure) => self.share_audio_lost(generation, failure).await,
            Msg::AudioLost(direction, failure) => self.audio_lost(direction, failure),
            Msg::MicEvent(generation, event) => {
                if self
                    .microphone
                    .as_ref()
                    .is_some_and(|mic| mic.capture.is_some() && mic.generation == generation)
                    && self.microphone_wanted.as_ref().is_some_and(audio::MicPermit::active)
                {
                    match event {
                        audio::MicEvent::Lost(error) => self.audio_lost(Direction::Capture, error),
                        audio::MicEvent::Activity(active) => {
                            self.emit(EngineEvent::VoiceActivity { track: None, active: Some(active) })
                        }
                        audio::MicEvent::FiltersUnavailable => self.problem(Failure::new(
                            FailureKind::MicrophoneProcessingUnavailable,
                            "Cannot process microphone blocks",
                        )),
                    }
                }
            }
            Msg::RemoteVoice(id, generation, active) => {
                if self
                    .remotes
                    .get(&id)
                    .is_some_and(|remote| remote.receiving.is_some() && remote.generation == generation)
                {
                    self.emit(EngineEvent::VoiceActivity { track: Some(id), active });
                }
            }
            Msg::Shutdown => {}
        }
    }

    #[expect(deprecated, reason = "`e2ee` encrypts media while leaving data messages available")]
    fn connect(&mut self, connect: Connect) {
        let Connect { connection, url, token, publish, encrypted } = connect;
        if self.links.contains_key(&connection) {
            self.drop_link(&connection, None, false);
        }
        let generation = self.next_generation();
        let mut options = RoomOptions::default();
        // Manage subscriptions individually so screen sharing requires a choice to watch.
        options.auto_subscribe = false;
        if encrypted {
            // Encrypt media only. Enabling data encryption as well would hide deafen notifications until
            // the key arrives.
            options.e2ee =
                Some(E2eeOptions { encryption_type: EncryptionType::Gcm, key_provider: self.keys.clone() });
        }
        let inbox = self.inbox.clone();
        let name = connection.clone();
        // Never aborted with its link: `joined` must receive the room of a canceled join to close it.
        tokio::spawn(async move {
            // Isolate SDK panics in a separate task so the join returns an error.
            let attempt = tokio::spawn(async move { Room::connect(&url, &token, options).await });
            let abort = attempt.abort_handle();
            let result = match tokio::time::timeout(CONNECT_TIMEOUT, attempt).await {
                Ok(Ok(result)) => result.map_err(connect_failure),
                Ok(Err(crashed)) => Err(unexpected(crashed)),
                Err(_) => {
                    abort.abort();
                    Err(lost_connection("The call server timed out"))
                }
            };
            let _ = inbox.send(Msg::Joined(name, generation, Box::new(result)));
        });
        self.links.insert(
            connection,
            Link { generation, publish, encrypted, room: None, _forward: None, state: None },
        );
    }

    async fn joined(&mut self, connection: ConnectionId, generation: u64, result: Joined) {
        if !self.links.get(&connection).is_some_and(|link| link.generation == generation) {
            // The caller canceled the join.
            if let Ok((room, _)) = result {
                self.close(room);
            }
            return;
        }
        let (room, mut room_events) = match result {
            Ok(joined) => joined,
            Err(failure) => return self.drop_link(&connection, Some(failure), false),
        };
        let inbox = self.inbox.clone();
        let name = connection.clone();
        let forward = Task(tokio::spawn(async move {
            while let Some(event) = room_events.recv().await {
                if inbox.send(Msg::Room(name.clone(), generation, Box::new(event))).is_err() {
                    break;
                }
            }
        }));
        let Some(link) = self.links.get_mut(&connection) else { return };
        // Send in order outside the actor since the SDK may wait through a reconnect.
        let local = room.local_participant();
        let (state, mut queue) = unbounded_channel();
        let sender = Task(tokio::spawn(async move {
            while let Some(packet) = queue.recv().await {
                if let Err(error) = local.publish_data(packet).await {
                    log::warn!(error:? = error; "Could not publish call status");
                }
            }
        }));
        link.state = Some((state, sender));
        link.room = Some(room);
        link._forward = Some(forward);
        let publish = link.publish;
        // Announce existing participants first to prevent a brief absence in the UI.
        let present: Vec<ParticipantId> = link
            .room
            .iter()
            .flat_map(|room| room.remote_participants().into_keys())
            .map(|identity| participant_id(&identity))
            .collect();
        for participant in present {
            self.emit(EngineEvent::ParticipantJoined { connection: connection.clone(), participant });
        }
        self.emit(EngineEvent::Connected(connection));
        if self.speaker.as_ref().is_none_or(|(worker, _)| worker.is_none()) {
            self.start_speaker();
        }
        if publish {
            if let Some(permit) = self.microphone_wanted.take() {
                self.set_microphone(Some(permit)).await;
            }
            if self.camera_wanted && self.camera.is_none() {
                self.start_camera();
            }
            self.publish_share().await;
        }
    }

    fn close(&mut self, room: Room) {
        self.closing.retain(|task| !task.is_finished());
        self.closing.push(tokio::spawn(async move {
            if let Err(error) = room.close().await {
                log::warn!(error:? = error; "Could not leave media room");
            }
        }));
    }

    /// Release the connection and all its tracks. Stop capture when removing the publisher.
    fn drop_link(&mut self, connection: &ConnectionId, failure: Option<Failure>, duplicate: bool) {
        let Some(link) = self.links.remove(connection) else { return };
        let gone: Vec<TrackId> = self
            .remotes
            .iter()
            .filter(|(_, remote)| remote.connection == *connection)
            .map(|(track, _)| track.clone())
            .collect();
        for track in gone {
            self.forget(&track);
        }
        if link.publish {
            self.stop_local();
            // Keep the share through a network interruption. Leaving or switching connections ends it.
            if failure.is_some() {
                self.interrupt_share();
            } else {
                self.discard_share();
            }
        }
        if let Some(room) = link.room {
            self.close(room);
        }
        self.speaking.remove(connection);
        self.emit_speaking();
        self.emit(EngineEvent::Disconnected { connection: connection.clone(), failure, duplicate });
    }

    /// Stop the microphone and camera until explicitly requested again.
    fn stop_local(&mut self) {
        self.microphone_wanted = None;
        self.camera_wanted = false;
        if self.microphone.take().is_some() {
            self.emit(EngineEvent::Microphone(false));
        }
        if let Some(camera) = self.camera.take() {
            if let Some(sid) = camera.published {
                self.frames.remove(&track_id(&sid));
            }
            self.emit(EngineEvent::Camera(None));
        }
    }

    /// Forget the share without unpublishing tracks after the connection has gone away.
    fn discard_share(&mut self) {
        let Some(share) = self.share.take() else { return };
        if let Some(sid) = share.video {
            self.frames.remove(&track_id(&sid));
        }
        self.emit(EngineEvent::Share(ShareState::Off));
    }

    /// Continue capture and republish tracks when a publisher is available.
    fn interrupt_share(&mut self) {
        let Some(share) = &mut self.share else { return };
        share.interrupted = true;
        share.sound = None;
        *share.preview.lock().unwrap_or_else(PoisonError::into_inner) = None;
        if let Some(sid) = share.video.take() {
            self.frames.remove(&track_id(&sid));
        }
        self.emit(EngineEvent::Share(ShareState::Interrupted));
    }

    fn leave(&mut self) {
        self.stop_local();
        self.discard_share();
        self.deafened = false;
        let connections: Vec<_> = self.links.keys().cloned().collect();
        for connection in connections {
            self.drop_link(&connection, None, false);
        }
        self.speaker = None;
        self.watched.clear();
        self.mixer.lock().unwrap_or_else(PoisonError::into_inner).clear();
        self.apm = Processor::shared(Processor::options(&self.apm));
        self.keys = key_provider();
        self.key_index = 0;
        self.frames.clear();
    }

    fn stop_receiving(&mut self, track: &TrackId) {
        if let Some(remote) = self.remotes.get_mut(track)
            && remote.receiving.take().is_some()
            && remote.source == TrackSource::Microphone
        {
            self.emit(EngineEvent::VoiceActivity { track: Some(track.clone()), active: None });
        }
        self.mixer.lock().unwrap_or_else(PoisonError::into_inner).remove(track);
        self.frames.remove(track);
    }

    fn forget(&mut self, track: &TrackId) {
        self.stop_receiving(track);
        self.remotes.remove(track);
    }

    fn announce(
        &mut self,
        connection: &ConnectionId,
        participant: &ParticipantId,
        publication: RemoteTrackPublication,
    ) {
        let Some(source) = source_of(publication.source()) else { return };
        let track = track_id(&publication.sid());
        let wanted = match source {
            TrackSource::Microphone | TrackSource::Camera => true,
            TrackSource::Screen | TrackSource::ScreenAudio => self.watched.contains(participant),
        };
        self.emit(EngineEvent::TrackPublished {
            connection: connection.clone(),
            participant: participant.clone(),
            track: track.clone(),
            source,
            muted: publication.is_muted(),
            encrypted: publication.encryption_type() != EncryptionType::None,
        });
        if !self.trusted(connection, &publication) {
            log::warn!("Skipping an unencrypted media track on an encrypted connection");
        } else if wanted {
            publication.set_subscribed(true);
        }
        self.remotes.insert(
            track,
            Remote {
                connection: connection.clone(),
                participant: participant.clone(),
                source,
                publication,
                receiving: None,
                generation: 0,
            },
        );
    }

    /// Ignore unencrypted media on an encrypted connection. The SFU could forge a cleartext track.
    fn trusted(&self, connection: &ConnectionId, publication: &RemoteTrackPublication) -> bool {
        publication.encryption_type() != EncryptionType::None
            || self.links.get(connection).is_some_and(|link| !link.encrypted)
    }

    fn subscribed(&mut self, track: RemoteTrack, id: TrackId) {
        let generation = self.next_generation();
        let Some(remote) = self.remotes.get_mut(&id) else { return };
        remote.generation = generation;
        // A screen subscription can arrive after the user stops watching.
        if matches!(remote.source, TrackSource::Screen | TrackSource::ScreenAudio)
            && !self.watched.contains(&remote.participant)
        {
            return remote.publication.set_subscribed(false);
        }
        match track {
            RemoteTrack::Video(video) => {
                self.frames.open(id.clone());
                let frames = Arc::clone(&self.frames);
                remote.receiving = Some(Task(tokio::spawn(video::receive(video.rtc_track(), id, frames))));
            }
            RemoteTrack::Audio(sound) => {
                let kind = if remote.source == TrackSource::ScreenAudio { Kind::Share } else { Kind::Voice };
                let mixer = Arc::clone(&self.mixer);
                mixer.lock().unwrap_or_else(PoisonError::into_inner).add(
                    id.clone(),
                    remote.participant.clone(),
                    kind,
                );
                let mut stream = NativeAudioStream::new(sound.rtc_track(), audio::RATE as i32, 2);
                let inbox = self.inbox.clone();
                remote.receiving = Some(Task(tokio::spawn(async move {
                    let mut meter = Meter::default();
                    let report = |active| {
                        let _ = inbox.send(Msg::RemoteVoice(id.clone(), generation, active));
                    };
                    loop {
                        let frame = if let Some(deadline) = meter.deadline() {
                            // Some devices stop sending packets entirely during silence.
                            match tokio::time::timeout_at(deadline.into(), stream.next()).await {
                                Ok(frame) => frame,
                                Err(_) => {
                                    if let Some(active) = meter.observe(&[], Instant::now()) {
                                        report(Some(active));
                                    }
                                    continue;
                                }
                            }
                        } else {
                            stream.next().await
                        };
                        let Some(frame) = frame else { break };
                        if kind == Kind::Voice
                            && let Some(active) = meter.observe(&frame.data, Instant::now())
                        {
                            report(Some(active));
                        }
                        mixer.lock().unwrap_or_else(PoisonError::into_inner).push(&id, &frame.data);
                    }
                    if kind == Kind::Voice {
                        report(None);
                    }
                })));
            }
        }
    }

    fn room_event(&mut self, connection: ConnectionId, event: RoomEvent) {
        let publishing = self.links.get(&connection).is_some_and(|link| link.publish);
        match event {
            RoomEvent::Connected { participants_with_tracks } => {
                for (participant, publications) in participants_with_tracks {
                    let id = participant_id(&participant.identity());
                    self.emit(EngineEvent::ParticipantJoined {
                        connection: connection.clone(),
                        participant: id.clone(),
                    });
                    for publication in publications {
                        self.announce(&connection, &id, publication);
                    }
                }
            }
            RoomEvent::ParticipantConnected(participant) => {
                let participant = participant_id(&participant.identity());
                self.emit(EngineEvent::ParticipantJoined { connection, participant });
            }
            RoomEvent::ParticipantDisconnected(participant) => {
                let participant = participant_id(&participant.identity());
                self.watched.remove(&participant);
                self.emit(EngineEvent::ParticipantLeft { connection, participant });
            }
            RoomEvent::TrackPublished { publication, participant } => {
                let participant = participant_id(&participant.identity());
                self.announce(&connection, &participant, publication);
            }
            RoomEvent::TrackUnpublished { publication, participant } => {
                let participant = participant_id(&participant.identity());
                let track = track_id(&publication.sid());
                let Some(source) = self.remotes.get(&track).map(|remote| remote.source) else { return };
                if source == TrackSource::Screen {
                    // Require a new decision to watch each new stream.
                    self.watched.remove(&participant);
                }
                self.forget(&track);
                self.emit(EngineEvent::TrackUnpublished { connection, participant, track, source });
            }
            RoomEvent::TrackSubscribed { track, publication, .. } => {
                self.subscribed(track, track_id(&publication.sid()));
            }
            RoomEvent::TrackUnsubscribed { publication, .. } => {
                self.stop_receiving(&track_id(&publication.sid()));
            }
            RoomEvent::TrackSubscriptionFailed { error, .. } => {
                self.problem(unexpected(format!("Could not subscribe to track: {error}")));
            }
            RoomEvent::TrackMuted { participant, publication } => {
                self.muted(&participant, &publication, true);
            }
            RoomEvent::TrackUnmuted { participant, publication } => {
                self.muted(&participant, &publication, false);
            }
            RoomEvent::ActiveSpeakersChanged { speakers } => {
                let speakers = speakers.iter().map(|one| participant_id(&one.identity())).collect();
                self.speaking.insert(connection, speakers);
                self.emit_speaking();
            }
            RoomEvent::ConnectionQualityChanged { quality, participant: Participant::Local(_) }
                if publishing =>
            {
                self.emit(EngineEvent::Quality(match quality {
                    ConnectionQuality::Excellent => CallQuality::Good,
                    ConnectionQuality::Good => CallQuality::Fair,
                    ConnectionQuality::Poor | ConnectionQuality::Lost => CallQuality::Poor,
                }));
            }
            RoomEvent::E2eeStateChanged {
                participant: Participant::Remote(participant),
                state: EncryptionState::MissingKey | EncryptionState::DecryptionFailed,
            } => {
                self.emit(EngineEvent::MissingKey(participant_id(&participant.identity())));
            }
            RoomEvent::LocalTrackPublished { .. } => self.apply_sender_key(),
            RoomEvent::LocalTrackRepublished { previous_sid, publication, .. } => {
                self.republished(&previous_sid, publication.sid());
                self.apply_sender_key();
            }
            RoomEvent::Reconnecting => self.emit(EngineEvent::Reconnecting(connection)),
            RoomEvent::Reconnected => {
                self.apply_sender_key();
                self.emit(EngineEvent::Reconnected(connection));
                // A share that could not be published during reconnect.
                if publishing {
                    let _ = self.inbox.send(Msg::ResumeShare);
                }
            }
            RoomEvent::DataReceived { payload, topic, participant: Some(participant), .. }
                if topic.as_deref() == Some(STATE_TOPIC) =>
            {
                let Some(&state) = payload.first() else { return };
                let identity = participant.identity();
                self.emit(EngineEvent::Deafened {
                    participant: participant_id(&identity),
                    deafened: state != 0,
                });
                if payload.len() > 1
                    && self.deafened
                    && let Some(link) = self.links.get(&connection)
                {
                    link.send_state(true, Some(identity), false);
                }
            }
            // Both participants now know each other. Earlier data from a new participant could be lost.
            RoomEvent::ParticipantActive(participant) => {
                if let Some(link) = self.links.get(&connection) {
                    link.send_state(self.deafened, Some(participant.identity()), true);
                }
            }
            RoomEvent::Disconnected { reason } => {
                let failure = (reason != DisconnectReason::ClientInitiated)
                    .then(|| lost_connection(format!("{reason:?}")));
                self.drop_link(&connection, failure, reason == DisconnectReason::DuplicateIdentity);
            }
            RoomEvent::E2eeStateChanged {
                participant: Participant::Remote(participant),
                state: EncryptionState::Ok,
            } => {
                self.emit(EngineEvent::KeyRecovered(participant_id(&participant.identity())));
            }
            // Other events have no effect on call media.
            _ => {}
        }
    }

    fn muted(&mut self, participant: &Participant, publication: &TrackPublication, muted: bool) {
        let Participant::Remote(participant) = participant else { return };
        let Some(source) = source_of(publication.source()) else { return };
        self.emit(EngineEvent::TrackMuted {
            participant: participant_id(&participant.identity()),
            track: track_id(&publication.sid()),
            source,
            muted,
        });
    }

    fn emit_speaking(&mut self) {
        let now: BTreeSet<ParticipantId> = self.speaking.values().flatten().cloned().collect();
        if now != self.speaking_sent {
            self.emit(EngineEvent::Speaking(now.iter().cloned().collect()));
            self.speaking_sent = now;
        }
    }

    /// Update each local encryptor's index explicitly when the key provider changes.
    fn apply_sender_key(&self) {
        for link in self.links.values().filter(|link| link.publish && link.encrypted) {
            let Some(room) = &link.room else { continue };
            let own = room.local_participant().identity();
            for ((identity, _), cryptor) in room.e2ee_manager().frame_cryptors() {
                if identity == own {
                    cryptor.set_key_index(i32::from(self.key_index));
                }
            }
        }
    }

    fn republished(&mut self, previous: &TrackSid, new: TrackSid) {
        let frames = Arc::clone(&self.frames);
        let renamed = |preview: &camera::Preview| {
            frames.open(track_id(&new));
            *preview.lock().unwrap_or_else(PoisonError::into_inner) = Some(track_id(&new));
        };
        if let Some(camera) = &mut self.camera
            && camera.published.as_ref() == Some(previous)
        {
            renamed(&camera.preview);
            camera.published = Some(new.clone());
            self.frames.remove(&track_id(previous));
            self.emit(EngineEvent::Camera(Some(track_id(&new))));
        } else if let Some(share) = &mut self.share {
            if share.video.as_ref() == Some(previous) {
                renamed(&share.preview);
                share.video = Some(new.clone());
                self.frames.remove(&track_id(previous));
                self.emit_share();
            } else if share.sound.as_ref() == Some(previous) {
                share.sound = Some(new);
            }
        }
    }

    async fn publish(&self, track: LocalTrack, options: TrackPublishOptions) -> Result<TrackSid, Failure> {
        let room = self.publishing().ok_or_else(|| lost_connection("No publishing connection"))?;
        let publication = room.local_participant().publish_track(track, options).await.map_err(unexpected)?;
        // New tracks start at index zero.
        self.apply_sender_key();
        Ok(publication.sid())
    }

    async fn unpublish(&self, sid: &TrackSid) {
        if let Some(room) = self.publishing()
            && let Err(error) = room.local_participant().unpublish_track(sid).await
        {
            log::warn!(error:? = error; "Could not unpublish media track");
        }
    }

    async fn set_microphone(&mut self, permit: Option<audio::MicPermit>) {
        self.microphone_wanted = permit.filter(audio::MicPermit::active);
        if self.microphone_wanted.is_none() {
            if let Some(microphone) = &mut self.microphone {
                microphone.capture = None;
                if let Some(track) = &microphone.track {
                    track.mute();
                }
            }
            return self.emit(EngineEvent::Microphone(false));
        }
        let microphone = self.microphone.get_or_insert_with(|| Microphone {
            generation: 0,
            capture: None,
            source: NativeAudioSource::new(AudioSourceOptions::default(), audio::RATE, 1, 100),
            track: None,
            device: None,
        });
        if microphone.capture.is_none() && !self.restart_microphone_capture() {
            return;
        }
        let Some(microphone) = &self.microphone else { return };
        if let Some(track) = &microphone.track {
            track.unmute();
        } else if self.publishing().is_some() {
            let source = RtcAudioSource::Native(microphone.source.clone());
            let track = LocalAudioTrack::create_audio_track("microphone", source);
            let options =
                TrackPublishOptions { source: LiveKitSource::Microphone, red: false, ..Default::default() };
            match self.publish(LocalTrack::Audio(track.clone()), options).await {
                Ok(_) => {
                    if let Some(microphone) = &mut self.microphone {
                        microphone.track = Some(track);
                    }
                }
                Err(failure) => {
                    // Close the device if it has no published track.
                    self.microphone = None;
                    self.problem(failure);
                    return self.emit(EngineEvent::Microphone(false));
                }
            }
        }
        // Publication can outlive a press. The capture worker has its own
        // permit check, so it is already silent while this future completes.
        let on = self.microphone_wanted.as_ref().is_some_and(audio::MicPermit::active);
        if !on
            && let Some(microphone) = &self.microphone
            && let Some(track) = &microphone.track
        {
            track.mute();
        }
        self.emit(EngineEvent::Microphone(on));
    }

    /// Open the selected device, returning `false` on failure.
    fn restart_microphone_capture(&mut self) -> bool {
        let generation = self.next_generation();
        let Some(microphone) = &mut self.microphone else { return false };
        microphone.capture = None;
        microphone.generation = generation;
        let inbox = self.inbox.clone();
        let Some(permit) = self.microphone_wanted.as_ref().filter(|p| p.active()) else { return false };
        let opened = audio::microphone(
            permit.clone(),
            self.selected_microphone.clone(),
            microphone.source.clone(),
            Arc::clone(&self.apm),
            tokio::runtime::Handle::current(),
            move |event| {
                let _ = inbox.send(Msg::MicEvent(generation, event));
            },
        );
        match opened {
            Ok((capture, fallback)) => {
                microphone.capture = Some(capture);
                microphone.device = audio::default_device_id(Direction::Capture);
                if fallback {
                    self.problem(Failure::new(
                        FailureKind::DeviceNotFound,
                        "The selected microphone is unavailable. Using the default.",
                    ));
                }
                true
            }
            Err(failure) => {
                if let Some(track) = &self.microphone.as_ref().and_then(|one| one.track.as_ref()) {
                    track.mute();
                }
                self.problem(failure);
                self.emit(EngineEvent::Microphone(false));
                false
            }
        }
    }

    fn restart_microphone(&mut self) {
        if self.microphone.as_ref().is_some_and(|microphone| microphone.capture.is_some()) {
            self.restart_microphone_capture();
        }
    }

    fn start_speaker(&mut self) {
        self.speaker = None;
        let inbox = self.inbox.clone();
        let started = audio::speaker(
            self.selected_speaker.clone(),
            Arc::clone(&self.mixer),
            Arc::clone(&self.apm),
            move |failure| {
                let _ = inbox.send(Msg::AudioLost(Direction::Render, failure));
            },
        );
        let worker = started.map_err(|failure| self.problem(failure)).ok();
        self.speaker = Some((worker, audio::default_device_id(Direction::Render)));
    }

    /// Retry an unresponsive device once. Fall back to the default if the device disappeared.
    fn audio_lost(&mut self, direction: Direction, failure: Failure) {
        self.problem(failure);
        let retry = self.restarts.retry(direction, Instant::now());
        match direction {
            Direction::Capture if retry => self.restart_microphone(),
            Direction::Render if retry => self.start_speaker(),
            Direction::Capture => {
                if let Some(microphone) = &mut self.microphone {
                    microphone.capture = None;
                    if let Some(track) = &microphone.track {
                        track.mute();
                    }
                }
                self.emit(EngineEvent::Microphone(false));
            }
            Direction::Render => {
                if let Some((worker, _)) = &mut self.speaker {
                    *worker = None;
                }
            }
        }
        self.refresh_devices();
    }

    /// Follow Windows defaults when the user has no preferred device.
    fn follow_default_devices(&mut self) {
        // A failed speaker waits for the default output to change, even with a preferred device: reopening
        // it on every tick would repeat the same error.
        if let Some((worker, seen)) = &mut self.speaker
            && (worker.is_none() || self.selected_speaker.is_none())
        {
            let current = audio::default_device_id(Direction::Render);
            if *seen != current {
                // With no output left there is nothing to open. Remember that, so a replug counts as a change.
                if worker.is_none() && current.is_none() {
                    *seen = None;
                } else {
                    self.start_speaker();
                    self.refresh_devices();
                }
            }
        }
        if self.selected_microphone.is_none()
            && let Some(microphone) = &self.microphone
            && microphone.capture.is_some()
            && microphone.device != audio::default_device_id(Direction::Capture)
        {
            self.restart_microphone_capture();
            self.refresh_devices();
        }
    }

    fn refresh_devices(&self) {
        let events = self.events.clone();
        let microphone = self.selected_microphone.clone();
        let speaker = self.selected_speaker.clone();
        let camera = self.selected_camera.clone();
        tokio::task::spawn_blocking(move || {
            let list = |result: Result<Vec<_>, Failure>| -> Arc<[_]> {
                result
                    .inspect_err(|failure| {
                        let _ = events.unbounded_send(EngineEvent::Problem(failure.clone()));
                    })
                    .unwrap_or_default()
                    .into()
            };
            let devices = MediaDevices {
                microphones: list(audio::devices(Direction::Capture)),
                speakers: list(audio::devices(Direction::Render)),
                cameras: list(camera::devices()),
                microphone,
                speaker,
                camera,
            };
            let _ = events.unbounded_send(EngineEvent::Devices(devices));
        });
    }

    async fn set_camera(&mut self, on: bool) {
        self.camera_wanted = on;
        if !on {
            self.stop_camera().await;
        } else if self.camera.is_none() && self.publishing().is_some() {
            self.start_camera();
        }
    }

    fn start_camera(&mut self) {
        let generation = self.next_generation();
        let preview = camera::Preview::default();
        let (opened, lost) = (self.inbox.clone(), self.inbox.clone());
        let capture = camera::start(
            self.selected_camera.clone(),
            Arc::clone(&self.frames),
            Arc::clone(&preview),
            move |result| {
                let _ = opened.send(Msg::CameraOpened(generation, Box::new(result)));
            },
            move |failure| {
                let _ = lost.send(Msg::CameraLost(generation, failure));
            },
        );
        match capture {
            Ok(capture) => {
                self.camera = Some(Camera { generation, _capture: capture, preview, published: None });
            }
            Err(failure) => self.problem(failure),
        }
    }

    async fn camera_opened(&mut self, generation: u64, result: camera::Opened) {
        if !self.camera.as_ref().is_some_and(|camera| camera.generation == generation) {
            return;
        }
        let published = match result {
            Ok((source, fallback)) => {
                if fallback {
                    self.problem(Failure::new(
                        FailureKind::DeviceNotFound,
                        "The selected camera is unavailable. Using another camera.",
                    ));
                }
                let track = LocalVideoTrack::create_video_track("camera", RtcVideoSource::Native(source));
                let options = TrackPublishOptions { source: LiveKitSource::Camera, ..Default::default() };
                self.publish(LocalTrack::Video(track), options).await
            }
            Err(failure) => Err(failure),
        };
        match published {
            Ok(sid) => {
                let id = track_id(&sid);
                if let Some(camera) = &mut self.camera {
                    self.frames.open(id.clone());
                    *camera.preview.lock().unwrap_or_else(PoisonError::into_inner) = Some(id.clone());
                    camera.published = Some(sid);
                }
                self.emit(EngineEvent::Camera(Some(id)));
            }
            Err(failure) => {
                self.camera_wanted = false;
                self.camera = None;
                self.problem(failure);
                self.emit(EngineEvent::Camera(None));
            }
        }
    }

    async fn stop_camera(&mut self) {
        if let Some(camera) = self.camera.take()
            && let Some(sid) = camera.published
        {
            // Stop the thread first to prevent a late preview from reappearing.
            drop(camera._capture);
            self.frames.remove(&track_id(&sid));
            self.unpublish(&sid).await;
        }
        self.emit(EngineEvent::Camera(None));
    }

    fn refresh_share_sources(&self) {
        let events = self.events.clone();
        let send = move |picker| {
            let _ = events.unbounded_send(EngineEvent::SharePicker(picker));
        };
        send(SharePicker::Loading);
        tokio::task::spawn_blocking(move || {
            let mut sources = match screen::sources() {
                Ok(sources) => sources,
                Err(failure) => return send(SharePicker::Unavailable(failure)),
            };
            // Report the available sources first and the slower thumbnails later.
            send(SharePicker::Sources(sources.as_slice().into()));
            // Capture one thumbnail at a time to avoid hangs and report each as it becomes available.
            for index in 0..sources.len() {
                if let Some(thumbnail) = screen::thumbnail(&sources[index].id) {
                    sources[index].thumbnail = Some(thumbnail);
                    send(SharePicker::Sources(sources.as_slice().into()));
                }
            }
        });
    }

    async fn start_share(&mut self, source: Option<ShareSourceId>, audio: ShareAudio) {
        self.stop_share().await;
        if self.publishing().is_none() {
            return self.problem(lost_connection("Join the call before sharing"));
        }
        let chosen = source
            .ok_or_else(|| Failure::new(FailureKind::NotFound, "Select a display or window"))
            .and_then(|source| screen::Chosen::parse(&source));
        let chosen = match chosen {
            Ok(chosen) => chosen,
            Err(failure) => return self.problem(failure),
        };
        self.emit(EngineEvent::Share(ShareState::Starting));
        let generation = self.next_generation();
        let preview = camera::Preview::default();
        let target = chosen.audio_target(audio);
        let (started, ended) = (self.inbox.clone(), self.inbox.clone());
        let capture = screen::start(
            chosen,
            Arc::clone(&self.frames),
            Arc::clone(&preview),
            move |source, title| {
                let _ = started.send(Msg::ShareFrame(generation, source, title));
            },
            move |failure| {
                let _ = ended.send(Msg::ShareEnded(generation, failure));
            },
        );
        match capture {
            Ok(capture) => {
                self.share = Some(Share {
                    generation,
                    _capture: capture,
                    audio_capture: None,
                    preview,
                    title: Arc::from(""),
                    target,
                    audio,
                    source: None,
                    sound_source: None,
                    interrupted: false,
                    video: None,
                    sound: None,
                });
            }
            Err(failure) => {
                self.problem(failure);
                self.emit(EngineEvent::Share(ShareState::Off));
            }
        }
    }

    /// Publish capture sources that lack a track when the first frame arrives or after reconnection.
    async fn publish_share(&mut self) {
        let Some(source) =
            self.share.as_ref().filter(|share| share.video.is_none()).and_then(|share| share.source.clone())
        else {
            return;
        };
        if self.publishing().is_none() {
            return;
        }
        let track = LocalVideoTrack::create_video_track("screen", RtcVideoSource::Native(source));
        let options = TrackPublishOptions {
            source: LiveKitSource::Screenshare,
            video_codec: VideoCodec::VP8,
            video_encoding: Some(VideoEncoding {
                max_bitrate: 8_000_000,
                max_framerate: f64::from(screen::FPS),
            }),
            simulcast: false,
            // Favor smooth motion under bandwidth or CPU pressure during game sharing.
            degradation_preference: Some(DegradationPreference::MaintainFramerate),
            ..Default::default()
        };
        let sid = match self.publish(LocalTrack::Video(track), options).await {
            Ok(sid) => sid,
            // Retry publication after a disconnection.
            Err(_)
                if self
                    .publishing()
                    .is_none_or(|room| room.connection_state() != ConnectionState::Connected) =>
            {
                return self.interrupt_share();
            }
            Err(failure) => {
                let lost = self.share.as_ref().is_some_and(|share| share.interrupted);
                self.stop_share().await;
                return self.problem(if lost {
                    Failure::new(FailureKind::ShareLost, failure.detail)
                } else {
                    failure
                });
            }
        };
        let Some(share) = &mut self.share else { return };
        self.frames.open(track_id(&sid));
        *share.preview.lock().unwrap_or_else(PoisonError::into_inner) = Some(track_id(&sid));
        share.video = Some(sid);
        self.publish_share_audio().await;
        self.emit_share();
    }

    async fn publish_share_audio(&mut self) {
        let Some(share) = &mut self.share else { return };
        let source = match (&share.sound_source, share.target) {
            (Some(source), _) => Ok(source.clone()),
            (None, Some(target)) => {
                let source = NativeAudioSource::new(AudioSourceOptions::default(), audio::RATE, 2, 100);
                let (inbox, generation) = (self.inbox.clone(), share.generation);
                let lost = move |failure| {
                    let _ = inbox.send(Msg::ShareAudioLost(generation, failure));
                };
                audio::share_audio(target, source.clone(), tokio::runtime::Handle::current(), lost).map(
                    |capture| {
                        share.audio_capture = Some(capture);
                        share.sound_source = Some(source.clone());
                        source
                    },
                )
            }
            (None, None) => {
                if std::mem::replace(&mut share.audio, ShareAudio::None) != ShareAudio::None {
                    self.problem(Failure::new(
                        FailureKind::CaptureDenied,
                        "System audio capture is unavailable for this source",
                    ));
                }
                return;
            }
        };
        let published = match source {
            Ok(source) => {
                let track =
                    LocalAudioTrack::create_audio_track("screen-audio", RtcAudioSource::Native(source));
                let options = TrackPublishOptions {
                    source: LiveKitSource::ScreenshareAudio,
                    dtx: false,
                    red: false,
                    ..Default::default()
                };
                self.publish(LocalTrack::Audio(track), options).await
            }
            Err(failure) => Err(failure),
        };
        let Some(share) = &mut self.share else { return };
        match published {
            Ok(sid) => share.sound = Some(sid),
            // Keep sharing video and report why audio is unavailable.
            Err(failure) => {
                share.end_audio();
                self.problem(failure);
            }
        }
    }

    /// Keep sharing video after the audio capture fails mid-share.
    async fn share_audio_lost(&mut self, generation: u64, failure: Failure) {
        let Some(share) = &mut self.share else { return };
        // A capture already given up on, such as one that failed to publish, has been reported.
        if share.generation != generation || share.audio_capture.is_none() {
            return;
        }
        share.end_audio();
        let published = share.video.is_some();
        if let Some(sid) = share.sound.take() {
            self.unpublish(&sid).await;
        }
        // Without a video track the share is still starting or interrupted.
        if published {
            self.emit_share();
        }
        self.problem(failure);
    }

    fn emit_share(&self) {
        let Some(share) = &self.share else { return };
        self.emit(EngineEvent::Share(ShareState::On {
            title: Some(Arc::clone(&share.title)),
            preview: share.video.as_ref().map(track_id),
            audio: share.audio,
        }));
    }

    async fn stop_share(&mut self) {
        let Some(share) = self.share.take() else { return };
        // Stop the capture threads before releasing resources.
        drop(share._capture);
        drop(share.audio_capture);
        if let Some(sid) = share.video {
            self.frames.remove(&track_id(&sid));
            self.unpublish(&sid).await;
        }
        if let Some(sid) = share.sound {
            self.unpublish(&sid).await;
        }
        self.emit(EngineEvent::Share(ShareState::Off));
    }

    fn watch(&mut self, track: &TrackId, watching: bool) {
        let Some(participant) = self.remotes.get(track).map(|remote| remote.participant.clone()) else {
            return;
        };
        if watching {
            self.watched.insert(participant.clone());
        } else {
            self.watched.remove(&participant);
        }
        let screen: Vec<TrackId> = self
            .remotes
            .iter()
            .filter(|(_, remote)| {
                remote.participant == participant
                    && matches!(remote.source, TrackSource::Screen | TrackSource::ScreenAudio)
            })
            .map(|(track, _)| track.clone())
            .collect();
        for track in screen {
            if let Some(remote) = self.remotes.get(&track) {
                let wanted = watching && self.trusted(&remote.connection, &remote.publication);
                remote.publication.set_subscribed(wanted);
            }
            // The SDK does not signal the end of a subscription canceled locally.
            if !watching {
                self.stop_receiving(&track);
            }
        }
    }

    fn set_volume(&self, participant: ParticipantId, kind: Kind, percent: u16) {
        self.mixer.lock().unwrap_or_else(PoisonError::into_inner).set_volume(participant, kind, percent);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn losing_one_audio_device_leaves_the_other_its_retry() {
        let mut restarts = Restarts::default();
        let unplugged = Instant::now();
        assert!(restarts.retry(Direction::Capture, unplugged));
        assert!(restarts.retry(Direction::Render, unplugged));
        let again = unplugged + Duration::from_secs(1);
        assert!(!restarts.retry(Direction::Capture, again));
        assert!(!restarts.retry(Direction::Render, again));
        assert!(restarts.retry(Direction::Render, again + Duration::from_secs(4)));
    }

    #[tokio::test]
    async fn failed_share_audio_is_reported_off_and_not_captured_again() {
        let (events, mut received) = mpsc::unbounded();
        let mut actor = Actor::new(unbounded_channel().0, events, Arc::default());
        actor.share = Some(Share {
            generation: 1,
            _capture: Worker::spawn("test-video", |_| {}).unwrap(),
            audio_capture: Some(Worker::spawn("test-audio", |_| {}).unwrap()),
            preview: camera::Preview::default(),
            title: Arc::from(""),
            target: Some(super::super::loopback::Target::AllButSalve),
            audio: ShareAudio::System,
            source: None,
            sound_source: None,
            interrupted: false,
            video: None,
            sound: None,
        });
        let lost = Failure::new(FailureKind::CaptureDenied, "test");
        actor.handle(Msg::ShareAudioLost(1, lost.clone())).await;
        assert_eq!(received.try_recv().ok(), Some(EngineEvent::Problem(lost)));
        // With no target left, republishing opens nothing and reports nothing.
        actor.publish_share_audio().await;
        assert!(received.try_recv().is_err());
        let share = actor.share.as_ref().unwrap();
        assert!(share.target.is_none() && share.audio_capture.is_none() && share.audio == ShareAudio::None);
    }
}
