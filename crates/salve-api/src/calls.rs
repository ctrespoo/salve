use crate::{Failure, MediaDeviceId, Person, RoomId, ShareSourceId, TrackId};
use std::sync::Arc;

/// The single call this device is participating in.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub room: RoomId,
    pub phase: CallPhase,
    pub connected_at_ms: Option<i64>,
    /// This device comes first.
    pub participants: Arc<[Participant]>,
    pub quality: CallQuality,
    pub encrypted: bool,
    /// The user's choices also apply while the call is connecting.
    pub microphone: bool,
    pub deafened: bool,
    pub share: ShareState,
    /// Screen share the user chose to watch.
    pub watching: Option<TrackId>,
    /// Capture failures leave the user in the call. The interface displays the reason.
    pub problem: Option<Failure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallPhase {
    /// The other person has not picked up yet.
    Ringing,
    Connecting,
    Connected,
    Reconnecting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallQuality {
    Unknown,
    Good,
    Fair,
    Poor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Participant {
    pub person: Person,
    /// One person can join from multiple devices.
    pub device: crate::DeviceId,
    pub me: bool,
    pub speaking: bool,
    /// `None` while unknown, including when this device is still connecting.
    pub microphone: Option<bool>,
    pub camera: Option<TrackId>,
    pub share: Option<RemoteShare>,
    /// The participant has stopped listening to the call. Only Salve advertises this state.
    pub deafened: bool,
    /// `false` while joining and after losing the connection.
    pub connected: bool,
    /// Missing decryption key for this participant's media.
    pub undecryptable: bool,
    /// Local volume, from 0 to 200, with 100 as the original volume. Other devices on the same account
    /// start muted to prevent echo.
    pub volume_percent: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteShare {
    pub track: TrackId,
    pub has_audio: bool,
    pub volume_percent: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShareState {
    Off,
    Starting,
    /// No one can see the screen share until the connection recovers.
    Interrupted,
    On {
        title: Option<Arc<str>>,
        preview: Option<TrackId>,
        audio: ShareAudio,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareAudio {
    None,
    /// Capture only the shared application's audio.
    Application,
    /// Capture system audio except Salve's own output.
    System,
}

/// How this device selects the source to share.
#[derive(Clone, Debug, PartialEq)]
pub enum SharePicker {
    Loading,
    /// Salve lists the available sources.
    Sources(Arc<[ShareSource]>),
    /// The browser or OS opens its own picker after confirmation.
    System {
        audio_may_be_available: bool,
    },
    Unavailable(Failure),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShareSource {
    pub id: ShareSourceId,
    pub kind: ShareSourceKind,
    pub title: Arc<str>,
    pub thumbnail: Option<Frame>,
    /// Audio options for this source, in order of preference.
    pub audio: Arc<[ShareAudio]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareSourceKind {
    Screen,
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotAnswered {
    Declined,
    TimedOut,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IncomingCall {
    pub room: RoomId,
    pub from: Person,
    pub video: bool,
}

/// Device-local input processing. Never applied to program or screen audio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MicrophoneProcessing {
    pub echo_cancellation: bool,
    pub noise_suppression: bool,
}

impl Default for MicrophoneProcessing {
    fn default() -> Self {
        Self { echo_cancellation: true, noise_suppression: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaDevices {
    pub microphones: Arc<[MediaDevice]>,
    pub speakers: Arc<[MediaDevice]>,
    pub cameras: Arc<[MediaDevice]>,
    pub microphone: Option<MediaDeviceId>,
    pub speaker: Option<MediaDeviceId>,
    pub camera: Option<MediaDeviceId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaDevice {
    pub id: MediaDeviceId,
    pub name: Arc<str>,
}

/// Packed BGRA frame. Clones share the pixel data.
#[derive(Clone, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<[u8]>,
    /// Increments on each frame so the renderer can skip unchanged content.
    pub sequence: u64,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({}x{} #{})", self.width, self.height, self.sequence)
    }
}

/// Rectangle in logical window pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Call video stays outside the event stream to avoid copying frames.
pub trait VideoOutput {
    fn method(&self) -> VideoMethod;

    /// Most recent frame, only for [`VideoMethod::Frames`].
    fn latest_frame(&self, track: &TrackId) -> Option<Frame>;

    /// Original width and height, if known.
    fn size(&self, track: &TrackId) -> Option<(u32, u32)>;

    /// Place a video above the interface in [`VideoMethod::Overlay`] mode. `None` hides it.
    /// The video sits above everything GPUI draws. `covers` cuts out open menus and dialogs, `clip` limits
    /// the visible area and `corner_radius` rounds the corners.
    fn place(&self, track: &TrackId, area: Option<Rect>, clip: Rect, corner_radius: f32, covers: &[Rect]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoMethod {
    /// The interface draws the frames.
    Frames,
    /// The platform draws the video in the requested rectangle.
    Overlay,
}
