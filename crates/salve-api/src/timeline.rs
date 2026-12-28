use crate::{EventId, Failure, MediaId, MessageId, Person, PreviewContent, RoomId};
use std::sync::Arc;

/// A Matrix thread belongs to a single room and its root event.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ThreadId {
    pub room: RoomId,
    pub root: EventId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadRelation {
    /// Approximate count supplied by Matrix, excluding the root.
    Root { replies: u32 },
    /// The original thread root, even for replies to other replies.
    Reply { root: EventId },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub room: RoomId,
    /// Ordered from oldest to newest.
    pub items: Arc<[TimelineItem]>,
    pub history: History,
    /// Event that anchored the view in earlier history. `None` at the live end.
    pub focus: Option<EventId>,
    /// Messages newer than `items`. Always `Complete` at the live end.
    pub newer: History,
}

#[derive(Clone, Debug, PartialEq)]
pub enum History {
    Idle,
    Loading,
    /// There are no more events in this direction.
    Complete,
    Failed(Failure),
}

#[derive(Clone, Debug, PartialEq)]
pub enum TimelineItem {
    /// Start of a day in local time.
    Day {
        timestamp_ms: i64,
    },
    /// Unread messages follow.
    NewMessages,
    Message(Arc<Message>),
    Notice {
        id: MessageId,
        who: Person,
        timestamp_ms: i64,
        notice: Notice,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    Created,
    Joined,
    Left,
    Invited(Person),
    InviteDeclined,
    Removed(Person),
    Banned(Person),
    Unbanned(Person),
    RoomRenamed {
        old: Option<Arc<str>>,
        new: Arc<str>,
    },
    TopicChanged(Arc<str>),
    RoomAvatarChanged,
    /// A change to permissions, access, history visibility or the room address.
    SettingsChanged,
    PinsChanged,
    EncryptionEnabled,
    Call(CallOutcome),
    /// `None` means the user has no custom display name.
    NameChanged {
        old: Option<Arc<str>>,
        new: Option<Arc<str>>,
    },
    AvatarChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallOutcome {
    /// In progress or completed.
    Started,
    /// Nobody answered.
    Missed,
    Declined,
}

/// Local filters for shared conversation history. No search terms or URLs are
/// forwarded to an external index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SharedFilter {
    PhotosAndVideos,
    Files,
    Voice,
    Links,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchSource {
    History,
    Bookmarks,
}

/// A single cross-room search per session. Starting or closing a search
/// cancels its previous request and discards the in-memory continuation.
#[derive(Clone, Debug, PartialEq)]
pub enum FindRequest {
    Start {
        rooms: Arc<[RoomId]>,
        text: Arc<str>,
        source: SearchSource,
    },
    /// One-use cursor returned by the preceding batch.
    Next(u64),
    Close,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MessageMatch {
    pub room: RoomId,
    pub message: FoundMessage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MatchPage {
    pub items: Vec<MessageMatch>,
    /// Distinct rooms checked so far, including unavailable rooms.
    pub checked: usize,
    pub total: usize,
    pub unavailable: usize,
    pub next: Option<u64>,
}

/// The provider can include all visible threads or only those the user
/// started or replied to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThreadFilter {
    #[default]
    All,
    Participated,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThreadEntry {
    pub root: FoundMessage,
    pub replies: u32,
    /// Absent when the latest reply is unavailable or its sender is ignored.
    pub latest: Option<FoundMessage>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ThreadPage {
    pub items: Arc<[ThreadEntry]>,
    /// Continue with the same room and filter.
    pub next: Option<Arc<str>>,
}

/// A search result, pinned message, bookmark or shared item.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundMessage {
    pub event: EventId,
    pub sender: Person,
    pub timestamp_ms: i64,
    pub content: PreviewContent,
    /// Metadata only. Full files are fetched separately on user request.
    pub attachment: Option<Arc<Media>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FoundMessages {
    pub items: Arc<[FoundMessage]>,
    /// Opaque continuation for this scan. `None` at the end.
    /// Search cursors are single-use after a successful fetch. Retry failed
    /// requests with the same cursor and restart expired searches from `None`.
    pub next: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: MessageId,
    /// `None` until the homeserver accepts the message.
    pub event: Option<EventId>,
    pub sender: Person,
    pub mine: bool,
    pub timestamp_ms: i64,
    pub body: Body,
    /// Display a Matrix action with its sender. Keep the text editable as-is.
    pub emote: bool,
    pub reply_to: Option<Reply>,
    pub thread: Option<ThreadRelation>,
    pub reactions: Arc<[Reaction]>,
    pub edited: bool,
    /// Pending change. Server rejection restores the previous message.
    pub change: Option<Change>,
    pub pinned: bool,
    /// People mentioned in the body as `@name` or by Matrix ID.
    pub mentions: Arc<[Person]>,
    pub mentions_me: bool,
    /// Public read positions anchored here. A later position also covers this message.
    pub read_by: Arc<[ReadReceipt]>,
    pub delivery: Delivery,
    pub can_edit: bool,
    pub can_delete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// `body` already contains the updated text.
    Editing,
    /// `body` still contains the original message.
    Deleting,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Text(Arc<str>),
    /// Public preview and editable Markdown. Show the hidden text only on request.
    Spoiler {
        preview: Arc<str>,
        source: Arc<str>,
    },
    Poll(crate::Poll),
    Location(crate::Place),
    Image(Media),
    Sticker(Media),
    Video(Media),
    Voice {
        media: Media,
        waveform: Arc<[u8]>,
    },
    File(Media),
    Deleted,
    /// The message key has not reached this device.
    Undecryptable,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub id: MediaId,
    /// Smaller preview, when available.
    pub thumbnail: Option<MediaId>,
    pub file_name: Arc<str>,
    /// Plain caption suitable for previews, with spoilers masked.
    pub caption: Option<Arc<str>>,
    /// Editable caption with spoiler delimiters. Absent for ordinary captions.
    pub spoiler_source: Option<Arc<str>>,
    pub mime: Arc<str>,
    pub size_bytes: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub id: MessageId,
    pub event: EventId,
    pub sender: Option<Person>,
    /// `None` while the original message remains unloaded.
    pub preview: Option<PreviewContent>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub key: Arc<str>,
    pub people: Arc<[Person]>,
    pub mine: bool,
    /// The server has not acknowledged adding or removing this account's reaction.
    pub pending: bool,
}

/// A public Matrix read position. A reply on its own is not a receipt.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadReceipt {
    pub person: Person,
    /// Time of the latest public receipt, when supplied by the provider.
    /// It does not say exactly when an earlier message was seen.
    pub timestamp_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Delivery {
    Sending {
        progress_percent: Option<u8>,
    },
    /// Queued for automatic delivery when the network returns.
    Queued,
    /// Accepted by the homeserver.
    Sent,
    /// A recipient device acknowledged delivery in a direct conversation.
    Delivered,
    Read {
        by: u32,
    },
    /// Retries automatically for `ServerUnavailable`.
    Failed(Failure),
}
