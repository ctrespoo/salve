//! The Web engine delegates to livekit-client via `js/bridge.js`.
//!
//! Serve `js/dist/e2ee-worker.mjs` from the same origin. See [`E2EE_WORKER_URL`] for the default location.

use crate::{CallEngine, Connect, ConnectionId, EngineEvent, EngineEvents, ParticipantId, TrackSource};
use futures_channel::mpsc;
use salve_api::{
    CallQuality, Failure, FailureKind, Frame, MediaDevice, MediaDeviceId, MediaDevices, MicrophoneProcessing,
    Rect, ShareAudio, SharePicker, ShareSourceId, ShareState, TrackId, VideoMethod, VideoOutput,
};
use serde::Deserialize;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::Arc,
};
use wasm_bindgen::prelude::*;

pub const E2EE_WORKER_URL: &str = "./salve-e2ee-worker.mjs";

#[wasm_bindgen(module = "/js/dist/bridge.js")]
extern "C" {
    type Bridge;

    #[wasm_bindgen(constructor, catch)]
    fn new(on_event: &Closure<dyn FnMut(String)>, worker_url: &str) -> Result<Bridge, JsValue>;
    #[wasm_bindgen(method, catch)]
    fn connect(
        this: &Bridge,
        id: &str,
        url: &str,
        token: &str,
        publish: bool,
        encrypted: bool,
    ) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch)]
    fn disconnect(this: &Bridge, id: &str) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch)]
    fn leave(this: &Bridge) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch)]
    fn close(this: &Bridge) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = setKey)]
    fn set_key(this: &Bridge, identity: &str, index: u8, key: &[u8]) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = useSenderKey)]
    fn use_sender_key(this: &Bridge, index: u8) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = setMicrophone)]
    fn set_microphone(this: &Bridge, on: bool) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = setMicrophoneProcessing)]
    fn set_microphone_processing(this: &Bridge, echo: bool, noise: bool) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = setCamera)]
    fn set_camera(this: &Bridge, on: bool) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = setDeafened)]
    fn set_deafened(this: &Bridge, deafened: bool) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = refreshShareSources)]
    fn refresh_share_sources(this: &Bridge) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = startShare)]
    fn start_share(this: &Bridge, audio: bool) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = stopShare)]
    fn stop_share(this: &Bridge) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = setWatching)]
    fn set_watching(this: &Bridge, track: &str, watching: bool) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = setVolume)]
    fn set_volume(this: &Bridge, identity: &str, share: bool, percent: u16) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = refreshDevices)]
    fn refresh_devices(this: &Bridge) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = selectDevice)]
    fn select_device(this: &Bridge, kind: &str, id: Option<&str>) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = videoWidth)]
    fn video_width(this: &Bridge, track: &str) -> Result<u32, JsValue>;
    #[wasm_bindgen(method, catch, js_name = videoHeight)]
    fn video_height(this: &Bridge, track: &str) -> Result<u32, JsValue>;
    #[wasm_bindgen(method, catch, js_name = hideVideo)]
    fn hide_video(this: &Bridge, track: &str) -> Result<(), JsValue>;
    #[wasm_bindgen(method, catch, js_name = placeVideo)]
    fn place_video(
        this: &Bridge,
        track: &str,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        clip_x: f32,
        clip_y: f32,
        clip_width: f32,
        clip_height: f32,
        radius: f32,
        covers: &[f32],
    ) -> Result<(), JsValue>;
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Source {
    Microphone,
    Camera,
    Screen,
    ScreenAudio,
}

impl From<Source> for TrackSource {
    fn from(source: Source) -> Self {
        match source {
            Source::Microphone => Self::Microphone,
            Source::Camera => Self::Camera,
            Source::Screen => Self::Screen,
            Source::ScreenAudio => Self::ScreenAudio,
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    MicrophoneDenied,
    MicrophoneProcessingUnavailable,
    CameraDenied,
    CaptureDenied,
    DeviceNotFound,
    PermissionDenied,
    ConnectionLost,
    ShareLost,
    Unexpected,
}

impl From<Kind> for FailureKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::MicrophoneDenied => Self::MicrophoneDenied,
            Kind::MicrophoneProcessingUnavailable => Self::MicrophoneProcessingUnavailable,
            Kind::CameraDenied => Self::CameraDenied,
            Kind::CaptureDenied => Self::CaptureDenied,
            Kind::DeviceNotFound => Self::DeviceNotFound,
            Kind::PermissionDenied => Self::PermissionDenied,
            Kind::ConnectionLost => Self::ConnectionLost,
            Kind::ShareLost => Self::ShareLost,
            Kind::Unexpected => Self::Unexpected,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Quality {
    Unknown,
    Good,
    Fair,
    Poor,
}

#[derive(Deserialize)]
struct Device {
    id: String,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
enum Audio {
    None,
    Application,
    System,
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum Wire {
    Connected {
        connection: String,
    },
    Reconnecting {
        connection: String,
    },
    Reconnected {
        connection: String,
    },
    Disconnected {
        connection: String,
        failure: Option<String>,
        duplicate: bool,
        #[serde(default)]
        refused: bool,
    },
    ParticipantJoined {
        connection: String,
        participant: String,
    },
    ParticipantLeft {
        connection: String,
        participant: String,
    },
    TrackPublished {
        connection: String,
        participant: String,
        track: String,
        source: Source,
        muted: bool,
        encrypted: bool,
    },
    TrackUnpublished {
        connection: String,
        participant: String,
        track: String,
        source: Source,
    },
    TrackMuted {
        participant: String,
        track: String,
        source: Source,
        muted: bool,
    },
    VoiceActivity {
        track: Option<String>,
        active: Option<bool>,
    },
    Speaking {
        connection: String,
        participants: Vec<String>,
    },
    Quality {
        quality: Quality,
    },
    MissingKey {
        participant: String,
    },
    KeyRecovered {
        participant: String,
    },
    Deafened {
        participant: String,
        deafened: bool,
    },
    Microphone {
        on: bool,
    },
    Camera {
        track: Option<String>,
    },
    ShareStarting,
    ShareInterrupted,
    ShareOn {
        track: String,
        audio: Audio,
    },
    ShareOff,
    SharePicker {
        supported: bool,
        audio: bool,
    },
    Devices {
        microphones: Vec<Device>,
        speakers: Vec<Device>,
        cameras: Vec<Device>,
        microphone: Option<String>,
        speaker: Option<String>,
        camera: Option<String>,
    },
    Problem {
        kind: Kind,
        detail: String,
    },
}

/// Speakers per SFU, combined for the application.
#[derive(Default)]
struct Speaking {
    rooms: BTreeMap<String, Vec<String>>,
    sent: BTreeSet<String>,
}

impl Speaking {
    fn update(&mut self, room: String, participants: Vec<String>) -> Option<EngineEvent> {
        self.rooms.insert(room, participants);
        let now: BTreeSet<String> = self.rooms.values().flatten().cloned().collect();
        if now == self.sent {
            return None;
        }
        let list = now.iter().map(|one| participant(one)).collect();
        self.sent = now;
        Some(EngineEvent::Speaking(list))
    }
}

fn connection(name: &str) -> ConnectionId {
    ConnectionId(name.into())
}

fn participant(name: &str) -> ParticipantId {
    ParticipantId(name.into())
}

fn devices(list: Vec<Device>) -> Arc<[MediaDevice]> {
    list.into_iter()
        .map(|device| MediaDevice { id: MediaDeviceId::new(device.id), name: device.name.into() })
        .collect()
}

fn translate(wire: Wire, speaking: &mut Speaking) -> Option<EngineEvent> {
    Some(match wire {
        Wire::Connected { connection: id } => EngineEvent::Connected(connection(&id)),
        Wire::Reconnecting { connection: id } => EngineEvent::Reconnecting(connection(&id)),
        Wire::Reconnected { connection: id } => EngineEvent::Reconnected(connection(&id)),
        Wire::Disconnected { connection: id, failure, duplicate, refused } => {
            let kind = if refused { FailureKind::ServerUnavailable } else { FailureKind::ConnectionLost };
            EngineEvent::Disconnected {
                duplicate,
                connection: connection(&id),
                failure: failure.map(|detail| Failure::new(kind, detail)),
            }
        }
        Wire::ParticipantJoined { connection: id, participant: who } => {
            EngineEvent::ParticipantJoined { connection: connection(&id), participant: participant(&who) }
        }
        Wire::ParticipantLeft { connection: id, participant: who } => {
            EngineEvent::ParticipantLeft { connection: connection(&id), participant: participant(&who) }
        }
        Wire::TrackPublished { connection: id, participant: who, track, source, muted, encrypted } => {
            EngineEvent::TrackPublished {
                connection: connection(&id),
                participant: participant(&who),
                track: TrackId::new(track),
                source: source.into(),
                muted,
                encrypted,
            }
        }
        Wire::TrackUnpublished { connection: id, participant: who, track, source } => {
            EngineEvent::TrackUnpublished {
                connection: connection(&id),
                participant: participant(&who),
                track: TrackId::new(track),
                source: source.into(),
            }
        }
        Wire::TrackMuted { participant: who, track, source, muted } => EngineEvent::TrackMuted {
            participant: participant(&who),
            track: TrackId::new(track),
            source: source.into(),
            muted,
        },
        Wire::VoiceActivity { track, active } => {
            EngineEvent::VoiceActivity { track: track.map(TrackId::new), active }
        }
        Wire::Speaking { connection, participants } => return speaking.update(connection, participants),
        Wire::Quality { quality } => EngineEvent::Quality(match quality {
            Quality::Unknown => CallQuality::Unknown,
            Quality::Good => CallQuality::Good,
            Quality::Fair => CallQuality::Fair,
            Quality::Poor => CallQuality::Poor,
        }),
        Wire::MissingKey { participant: who } => EngineEvent::MissingKey(participant(&who)),
        Wire::KeyRecovered { participant: who } => EngineEvent::KeyRecovered(participant(&who)),
        Wire::Deafened { participant: who, deafened } => {
            EngineEvent::Deafened { participant: participant(&who), deafened }
        }
        Wire::Microphone { on } => EngineEvent::Microphone(on),
        Wire::Camera { track } => EngineEvent::Camera(track.map(TrackId::new)),
        Wire::ShareStarting => EngineEvent::Share(ShareState::Starting),
        Wire::ShareInterrupted => EngineEvent::Share(ShareState::Interrupted),
        Wire::ShareOn { track, audio } => EngineEvent::Share(ShareState::On {
            title: None,
            preview: Some(TrackId::new(track)),
            audio: match audio {
                Audio::None => ShareAudio::None,
                Audio::Application => ShareAudio::Application,
                Audio::System => ShareAudio::System,
            },
        }),
        Wire::ShareOff => EngineEvent::Share(ShareState::Off),
        Wire::SharePicker { supported, audio } => EngineEvent::SharePicker(if supported {
            SharePicker::System { audio_may_be_available: audio }
        } else {
            SharePicker::Unavailable(Failure::new(
                FailureKind::CaptureDenied,
                "This browser cannot share a screen",
            ))
        }),
        Wire::Devices { microphones, speakers, cameras, microphone, speaker, camera } => {
            EngineEvent::Devices(MediaDevices {
                microphones: devices(microphones),
                speakers: devices(speakers),
                cameras: devices(cameras),
                microphone: microphone.map(MediaDeviceId::new),
                speaker: speaker.map(MediaDeviceId::new),
                camera: camera.map(MediaDeviceId::new),
            })
        }
        Wire::Problem { kind, detail } => EngineEvent::Problem(Failure::new(kind.into(), detail)),
    })
}

struct Shared {
    /// `None` when the browser could not create the bridge. The failure has already been reported.
    bridge: Option<Bridge>,
    events: mpsc::UnboundedSender<EngineEvent>,
    _on_event: Closure<dyn FnMut(String)>,
}

impl Shared {
    fn call(&self, action: impl FnOnce(&Bridge) -> Result<(), JsValue>) {
        let Some(bridge) = &self.bridge else { return };
        if let Err(error) = action(bridge) {
            report(&self.events, format!("{error:?}"));
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.call(Bridge::close);
    }
}

fn report(events: &mpsc::UnboundedSender<EngineEvent>, detail: String) {
    // No receiver remains to notify.
    let _ = events.unbounded_send(EngineEvent::Problem(Failure::new(FailureKind::Unexpected, detail)));
}

/// Web call engine. Lives on the browser main thread.
pub struct Engine(Rc<Shared>);

impl Engine {
    pub fn new() -> (Self, EngineEvents<EngineEvent>) {
        Self::with_worker_url(E2EE_WORKER_URL)
    }

    /// Override the default path when serving the E2EE worker elsewhere.
    pub fn with_worker_url(worker_url: &str) -> (Self, EngineEvents<EngineEvent>) {
        let (events, receiver) = mpsc::unbounded();
        let sender = events.clone();
        let speaking = RefCell::new(Speaking::default());
        let on_event = Closure::new(move |line: String| match serde_json::from_str::<Wire>(&line) {
            Ok(wire) => {
                if let Some(event) = translate(wire, &mut speaking.borrow_mut()) {
                    let _ = sender.unbounded_send(event);
                }
            }
            Err(error) => report(&sender, format!("Invalid media bridge event: {error}")),
        });
        let bridge =
            Bridge::new(&on_event, worker_url).map_err(|error| report(&events, format!("{error:?}"))).ok();
        (Self(Rc::new(Shared { bridge, events, _on_event: on_event })), receiver)
    }
}

impl CallEngine for Engine {
    fn connect(&self, connect: Connect) {
        let Connect { connection, url, token, publish, encrypted } = connect;
        self.0.call(|bridge| bridge.connect(&connection.0, &url, &token, publish, encrypted));
    }
    fn disconnect(&self, connection: &ConnectionId) {
        self.0.call(|bridge| bridge.disconnect(&connection.0));
    }
    fn leave(&self) {
        self.0.call(Bridge::leave);
    }
    fn set_key(&self, participant: &ParticipantId, index: u8, key: &[u8]) {
        self.0.call(|bridge| bridge.set_key(&participant.0, index, key));
    }
    fn use_sender_key(&self, index: u8) {
        self.0.call(|bridge| bridge.use_sender_key(index));
    }
    fn set_microphone(&self, on: bool) {
        self.0.call(|bridge| bridge.set_microphone(on));
    }
    fn set_microphone_processing(&self, options: MicrophoneProcessing) {
        self.0.call(|bridge| {
            bridge.set_microphone_processing(options.echo_cancellation, options.noise_suppression)
        });
    }
    fn set_camera(&self, on: bool) {
        self.0.call(|bridge| bridge.set_camera(on));
    }
    fn set_deafened(&self, deafened: bool) {
        self.0.call(|bridge| bridge.set_deafened(deafened));
    }
    fn refresh_share_sources(&self) {
        self.0.call(Bridge::refresh_share_sources);
    }
    fn start_share(&self, _: Option<&ShareSourceId>, audio: ShareAudio) {
        self.0.call(|bridge| bridge.start_share(audio != ShareAudio::None));
    }
    fn stop_share(&self) {
        self.0.call(Bridge::stop_share);
    }
    fn set_watching(&self, track: &TrackId, watching: bool) {
        self.0.call(|bridge| bridge.set_watching(track.as_str(), watching));
    }
    fn set_participant_volume(&self, participant: &ParticipantId, percent: u16) {
        self.0.call(|bridge| bridge.set_volume(&participant.0, false, percent.min(200)));
    }
    fn set_share_volume(&self, participant: &ParticipantId, percent: u16) {
        self.0.call(|bridge| bridge.set_volume(&participant.0, true, percent.min(200)));
    }
    fn refresh_devices(&self) {
        self.0.call(Bridge::refresh_devices);
    }
    fn select_microphone(&self, device: Option<&MediaDeviceId>) {
        self.0.call(|bridge| bridge.select_device("audioinput", device.map(MediaDeviceId::as_str)));
    }
    fn select_speaker(&self, device: Option<&MediaDeviceId>) {
        self.0.call(|bridge| bridge.select_device("audiooutput", device.map(MediaDeviceId::as_str)));
    }
    fn select_camera(&self, device: Option<&MediaDeviceId>) {
        self.0.call(|bridge| bridge.select_device("videoinput", device.map(MediaDeviceId::as_str)));
    }
    fn video(&self) -> Rc<dyn VideoOutput> {
        Rc::new(Overlay(Rc::clone(&self.0)))
    }
}

struct Overlay(Rc<Shared>);

impl VideoOutput for Overlay {
    fn method(&self) -> VideoMethod {
        VideoMethod::Overlay
    }

    fn latest_frame(&self, _: &TrackId) -> Option<Frame> {
        None
    }

    fn size(&self, track: &TrackId) -> Option<(u32, u32)> {
        let bridge = self.0.bridge.as_ref()?;
        let width = bridge.video_width(track.as_str()).ok()?;
        let height = bridge.video_height(track.as_str()).ok()?;
        (width > 0 && height > 0).then_some((width, height))
    }

    fn place(&self, track: &TrackId, area: Option<Rect>, clip: Rect, corner_radius: f32, covers: &[Rect]) {
        let covers: Vec<f32> =
            covers.iter().flat_map(|cover| [cover.x, cover.y, cover.width, cover.height]).collect();
        self.0.call(|bridge| match area {
            Some(area) => bridge.place_video(
                track.as_str(),
                area.x,
                area.y,
                area.width,
                area.height,
                clip.x,
                clip.y,
                clip.width,
                clip.height,
                corner_radius,
                &covers,
            ),
            None => bridge.hide_video(track.as_str()),
        });
    }
}
