use salve_api::{
    CallQuality, Failure, MediaDeviceId, MediaDevices, MicrophoneProcessing, ShareAudio, SharePicker,
    ShareSourceId, ShareState, TrackId, VideoOutput,
};
use std::{rc::Rc, sync::Arc};

/// Caller-assigned identifier for an SFU connection, such as its URL.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConnectionId(pub Arc<str>);

/// SFU participant identity from the token. Also identifies the recipient of E2EE keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParticipantId(pub Arc<str>);

/// Parameters for joining an SFU. A call has one connection per active SFU.
#[derive(Clone)]
pub struct Connect {
    pub connection: ConnectionId,
    /// A `ws://` or `wss://` URL.
    pub url: String,
    pub token: String,
    /// True only for the single SFU where this device publishes.
    pub publish: bool,
    /// Encrypt and decrypt media with keys supplied via [`CallEngine::set_key`].
    pub encrypted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(target_arch = "wasm32", derive(serde::Deserialize), serde(rename_all = "camelCase"))]
pub enum TrackSource {
    Microphone,
    Camera,
    Screen,
    ScreenAudio,
}

/// Topic for the Salve deafen signal. The first byte is 1 for deafened. A second byte asks other deafened
/// devices to reply.
#[cfg(windows)]
pub(crate) const STATE_TOPIC: &str = "salve.state";

#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    Connected(ConnectionId),
    Reconnecting(ConnectionId),
    Reconnected(ConnectionId),
    /// The connection ended. An intentional disconnect has `failure` set to `None`.
    Disconnected {
        connection: ConnectionId,
        failure: Option<Failure>,
        /// The SFU disconnected this client when another client joined with the same identity.
        duplicate: bool,
    },
    /// Report existing SFU participants before [`EngineEvent::Connected`].
    ParticipantJoined {
        connection: ConnectionId,
        participant: ParticipantId,
    },
    ParticipantLeft {
        connection: ConnectionId,
        participant: ParticipantId,
    },
    /// Remote track announcement. Subscribe to microphone and camera automatically. Screen and system audio
    /// require [`CallEngine::set_watching`]. Never subscribe to a cleartext track on an encrypted
    /// connection.
    TrackPublished {
        connection: ConnectionId,
        participant: ParticipantId,
        track: TrackId,
        source: TrackSource,
        muted: bool,
        encrypted: bool,
    },
    TrackUnpublished {
        connection: ConnectionId,
        participant: ParticipantId,
        track: TrackId,
        source: TrackSource,
    },
    TrackMuted {
        participant: ParticipantId,
        track: TrackId,
        source: TrackSource,
        muted: bool,
    },
    /// Server estimate used only while a microphone has no local level meter.
    Speaking(Arc<[ParticipantId]>),
    /// A level transition from the local mic (no track ID) or a decoded remote mic.
    /// An unavailable meter restores the server fallback until the next measurement.
    VoiceActivity {
        track: Option<TrackId>,
        active: Option<bool>,
    },
    Quality(CallQuality),
    /// No key is available to decrypt media from this participant.
    MissingKey(ParticipantId),
    /// The missing key arrived.
    KeyRecovered(ParticipantId),
    /// Another Salve device changed its deafen state. Sent only over the SFU.
    Deafened {
        participant: ParticipantId,
        deafened: bool,
    },
    /// Actual state of this device's microphone.
    Microphone(bool),
    /// Local camera track for preview.
    Camera(Option<TrackId>),
    /// A network drop sets [`ShareState::Interrupted`] and keeps capture running for republication on
    /// reconnect. [`CallEngine::leave`] stops capture.
    Share(ShareState),
    SharePicker(SharePicker),
    Devices(MediaDevices),
    /// A recoverable error such as denied capture, a closed window or a disconnected device.
    Problem(Failure),
}

/// Send nonblocking engine requests. Observe results via [`EngineEvent`].
///
/// On the Web, invoke [`CallEngine::start_share`], [`CallEngine::set_camera`] and
/// [`CallEngine::set_microphone`] during a user gesture.
pub trait CallEngine {
    fn connect(&self, connect: Connect);
    fn disconnect(&self, connection: &ConnectionId);
    /// Leave all SFUs, stop capture and forget media keys.
    fn leave(&self);

    /// Store a participant's 32 random key bytes without changing the sending index. Accept local and
    /// remote keys even before connecting.
    fn set_key(&self, participant: &ParticipantId, index: u8, key: &[u8]);
    /// Use the key at this index for current and future local publications.
    fn use_sender_key(&self, index: u8);

    fn set_microphone(&self, on: bool);
    /// Change only microphone input filters. Never opens a microphone or unmutes a track.
    fn set_microphone_processing(&self, options: MicrophoneProcessing);
    fn set_camera(&self, on: bool);
    /// Silence remote audio and notify other participants via the SFU. Leave microphone state unchanged.
    fn set_deafened(&self, deafened: bool);

    /// Emits [`EngineEvent::SharePicker`] for the source list and subsequent thumbnails.
    fn refresh_share_sources(&self);
    /// Use `None` for `source` when the browser provides a picker.
    fn start_share(&self, source: Option<&ShareSourceId>, audio: ShareAudio);
    fn stop_share(&self);

    /// Start or stop receiving this publisher's screen and its audio.
    fn set_watching(&self, track: &TrackId, watching: bool);
    /// A volume of 100 preserves the original level.
    fn set_participant_volume(&self, participant: &ParticipantId, percent: u16);
    fn set_share_volume(&self, participant: &ParticipantId, percent: u16);

    /// Responds with [`EngineEvent::Devices`].
    fn refresh_devices(&self);
    /// Use `None` for the system default. Applies to this call and future calls.
    fn select_microphone(&self, device: Option<&MediaDeviceId>);
    fn select_speaker(&self, device: Option<&MediaDeviceId>);
    fn select_camera(&self, device: Option<&MediaDeviceId>);

    /// Call video accessors for use on the UI thread.
    fn video(&self) -> Rc<dyn VideoOutput>;
}
