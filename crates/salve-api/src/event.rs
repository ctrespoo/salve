use crate::*;
use std::sync::Arc;

/// Each snapshot replaces the previous snapshot for the same subject.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Session(SessionState),
    Connection(Connection),
    OwnPresence(OwnPresence),
    SocialSharing(SocialSharing),
    ContactSignals(Arc<[ContactSignal]>),
    /// Clear unverified claims immediately when access or the authority changes.
    Recognition {
        member: CommunityMember,
        value: Option<Arc<Recognition>>,
    },
    Security(Security),
    /// `None` closes the verification UI.
    Verification(Option<Verification>),
    Rooms(Arc<[Arc<Room>]>),
    Communities(Arc<[Arc<Community>]>),
    Members {
        room: RoomId,
        members: Arc<[Member]>,
    },
    Timeline(Arc<Timeline>),
    /// The room's active side panel. Ignore updates after switching threads.
    Thread {
        root: EventId,
        timeline: Arc<Timeline>,
    },
    /// Up to three other people currently typing, even without an open
    /// timeline. An empty update clears the room's indicator.
    Typing {
        room: RoomId,
        people: Arc<[Person]>,
    },
    /// A new message eligible for notification. Historical messages never trigger this event.
    Notify(Notification),
    Call(Option<Arc<Call>>),
    /// An outgoing call ended without connecting. Accompanies `Call(None)`.
    CallNotAnswered {
        room: RoomId,
        reason: NotAnswered,
    },
    /// The call failed to connect or ended permanently. Accompanies `Call(None)`.
    CallFailed {
        room: RoomId,
        failure: Failure,
    },
    /// Saved Matrix IDs from this account, sorted and deduplicated.
    Contacts(Arc<[UserId]>),
    /// Users ignored by this account.
    Ignored(Arc<[Person]>),
    /// `None` stops the incoming call alert.
    IncomingCall(Option<IncomingCall>),
    SharePicker(SharePicker),
    MediaDevices(MediaDevices),
    Finished {
        request: RequestId,
        result: Result<Outcome, Failure>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done,
    Provider(Provider),
    StickerPacks(Arc<[StickerPack]>),
    Room(RoomId),
    /// Created Space. `missing` lists the initial channels the provider could not create.
    Community {
        id: RoomId,
        missing: Arc<[Arc<str>]>,
    },
    People(Arc<[Person]>),
    Directory(DirectoryPage),
    RoomDirectory(RoomDirectory),
    RecoveryKey(Secret),
    /// The provider requested a password to finish signing out this device.
    DevicePasswordRequired(DeviceId),
    Link(Arc<str>),
    Media(Arc<[u8]>),
    Messages(FoundMessages),
    /// First visible message, or `None` if the window near this instant has no messages.
    MessageAt(Option<EventId>),
    Activity(ActivityPage),
    Threads(ThreadPage),
    Matches(MatchPage),
    PartialForward(Arc<[ForwardFailure]>),
    TextDrafts(Vec<TextDraft>),
    Profile(Profile),
    /// `None` if the homeserver does not support this profile field.
    ProfileStyle(Option<ProfileStyle>),
    DeviceStyle(ProfileStyle),
    ProfileUpload {
        slot: ProfileSlot,
        id: ProfileMediaId,
    },
    ProfileFrames(Arc<Vec<ProfileFrame>>),
    KeywordAlerts(Arc<[crate::AlertWord]>),
}

/// A destination that did not accept every forwarded message.
#[derive(Clone, Debug, PartialEq)]
pub struct ForwardFailure {
    pub room: RoomId,
    /// One-based positions in the source selection, ordered chronologically.
    pub positions: Vec<usize>,
    pub first_problem: FailureKind,
}

/// One provider notification resolved with the device's current room access.
#[derive(Clone, Debug, PartialEq)]
pub struct ActivityItem {
    pub room: RoomId,
    pub message: FoundMessage,
    pub thread: Option<EventId>,
    /// A provider highlight or a direct mention resolved after decryption.
    pub highlighted: bool,
    /// This is the provider's read flag, independent of viewing the activity list.
    pub read: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActivityPage {
    pub items: Arc<[ActivityItem]>,
    pub next: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub room: RoomId,
    pub event: EventId,
    pub thread: Option<EventId>,
    pub room_name: Arc<str>,
    pub sender: Person,
    pub content: PreviewContent,
    pub mention: bool,
}
