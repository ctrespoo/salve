use crate::{CallOutcome, EventId, MediaId, ProfileMediaId, RoomId, UserId};
use std::sync::Arc;

/// Control characters and bidirectional overrides, which can disguise displayed text.
pub fn disguises_text(c: char) -> bool {
    c.is_control() || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// A personal inbox list represented by a Matrix user tag (`u.*`).
/// The label is case-sensitive. Other clients' tags must round-trip exactly.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ChatList(Arc<str>);

impl ChatList {
    pub const MAX_CHARS: usize = 32;

    /// Reject empty, padded, overlong and control-containing labels. Never
    /// silently truncate an existing tag: that could select a different list.
    pub fn new(name: &str) -> Option<Self> {
        if name.is_empty()
            || name.len() > Self::MAX_CHARS * 4
            || name.trim() != name
            || name.chars().count() > Self::MAX_CHARS
            || name.chars().any(disguises_text)
        {
            return None;
        }
        Some(Self(name.into()))
    }

    pub fn name(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub id: UserId,
    pub name: Arc<str>,
    pub avatar: Option<MediaId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Online,
    Away,
    Busy,
    Offline,
    /// The homeserver does not report presence.
    Unknown,
}

/// The presence requested by this device. Other devices may still announce activity.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    #[default]
    Online,
    Away,
    Busy,
    Invisible,
}

impl Availability {
    /// Only visible accounts can attach a public, single-line Matrix status message.
    pub fn valid_status(self, message: &str) -> bool {
        (self != Self::Invisible || message.is_empty())
            && message.len() <= 4 * Self::STATUS_LIMIT
            && message.chars().count() <= Self::STATUS_LIMIT
            && ProfileStyle::valid_bio(message)
    }

    pub const STATUS_LIMIT: usize = 100;

    pub fn requested(self) -> Presence {
        match self {
            Self::Online | Self::Busy => Presence::Online,
            Self::Away => Presence::Away,
            Self::Invisible => Presence::Offline,
        }
    }
}

/// Independent opt-ins scoped to one account and device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct SocialSharing {
    pub presence: bool,
    pub profile: bool,
}

/// A visible direct chat or card with its existing direct room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SocialTarget {
    pub user: UserId,
    pub room: RoomId,
    pub card: bool,
}

/// Ephemeral observations for a focused peer. Never persisted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContactSignal {
    pub user: UserId,
    pub presence: Option<Presence>,
    pub style: Option<ProfileStyle>,
}

/// Local setting and the latest observation from the provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnPresence {
    pub mode: Availability,
    pub observed: Presence,
    pub status: Option<Arc<str>>,
}

/// A display name published in this account's membership event for one room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomNickname(Arc<str>);

impl RoomNickname {
    pub const MAX_CHARS: usize = 64;

    /// Names can use any script. Reject line breaks and directional overrides.
    pub fn new(value: &str) -> Option<Self> {
        let name = value.trim();
        Self::valid(name).then(|| Self(name.into()))
    }

    pub fn valid(name: &str) -> bool {
        !name.is_empty()
            && name.len() <= 4 * Self::MAX_CHARS
            && name.chars().count() <= Self::MAX_CHARS
            && name.chars().any(|c| !c.is_whitespace() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{feff}'))
            && ProfileStyle::valid_bio(name)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A direct chat, group or channel this account has joined or been invited to.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub id: RoomId,
    pub name: Arc<str>,
    pub topic: Option<Arc<str>>,
    pub avatar: Option<MediaId>,
    pub kind: RoomKind,
    pub membership: Membership,
    /// Raw display name from this account's current membership, before disambiguation.
    pub nickname: Option<Arc<str>>,
    pub encryption: Encryption,
    /// Unread messages and missed calls.
    pub unread: u32,
    pub mentions: u32,
    /// The user manually marked this conversation unread.
    pub marked_unread: bool,
    pub favourite: bool,
    /// Custom account tag, independent of a user's low-priority tag in another client.
    pub archived: bool,
    /// Personal inbox ordering. Independent of the room's shared pinned events.
    pub chat_pinned: bool,
    /// Personal Matrix tags. A conversation may appear in several lists.
    pub lists: Arc<[ChatList]>,
    pub notify: NotifyMode,
    /// `None` if the room uses a join rule that Salve cannot represent.
    pub access: Option<Access>,
    pub history: Option<HistoryAccess>,
    pub pinned: Arc<[EventId]>,
    /// Private references, newest saved event first.
    pub bookmarks: Arc<[EventId]>,
    pub latest: Option<Preview>,
    /// Sort key for the inbox. Falls back to the time of joining or invitation for an empty room.
    pub active_ms: i64,
    pub member_count: u32,
    pub permissions: Permissions,
    /// Ongoing call, even if this account is outside it.
    pub call: Option<RoomCall>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RoomKind {
    /// An encrypted room created for this account only. If a different client
    /// changes access, show a warning and disallow posting.
    Notes {
        isolated: bool,
    },
    Direct {
        with: Person,
        presence: Presence,
        status: Option<Arc<str>>,
    },
    Group,
    Text,
    /// Only authorized contributors may post.
    Announcements,
    Voice,
}

impl Room {
    /// Salve offers room-local names in joined groups and channels.
    pub fn can_set_nickname(&self) -> bool {
        self.membership == Membership::Joined
            && matches!(
                self.kind,
                RoomKind::Group | RoomKind::Text | RoomKind::Announcements | RoomKind::Voice
            )
    }
}

impl RoomKind {
    /// Only individual conversations exchange public read receipts.
    pub fn is_direct(&self) -> bool {
        matches!(self, Self::Direct { .. })
    }

    /// Standalone conversations share the inbox and bubble layout.
    pub fn is_chat(&self) -> bool {
        matches!(self, Self::Notes { .. } | Self::Direct { .. } | Self::Group)
    }

    pub fn is_notes(&self) -> bool {
        matches!(self, Self::Notes { .. })
    }

    /// A conversation with one person or with the account itself.
    pub fn is_personal(&self) -> bool {
        matches!(self, Self::Direct { .. } | Self::Notes { .. })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Membership {
    Joined,
    Invited { by: Option<Person> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encryption {
    Encrypted,
    NotEncrypted,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    /// Stable Matrix ID, absent for a pending local echo.
    pub event: Option<EventId>,
    /// Confirmed by the peer, including when the timeline is closed.
    pub receipt: Option<crate::Delivery>,
    pub sender: Option<Person>,
    pub mine: bool,
    pub content: PreviewContent,
    pub timestamp_ms: i64,
    /// Local message awaiting acknowledgement from the homeserver.
    pub pending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PreviewContent {
    Location,
    Text(Arc<str>),
    Image,
    Sticker,
    Video,
    Voice { duration_ms: u64 },
    File(Arc<str>),
    Call(CallOutcome),
    Deleted,
    Undecryptable,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoomCall {
    pub participants: Arc<[RoomCallMember]>,
}

/// Outside the call only membership is available. Clients may also announce `sharing`.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomCallMember {
    pub person: Person,
    pub sharing: Option<bool>,
}

/// Actions available to this account according to the room's actual power levels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Permissions {
    pub send: bool,
    pub invite: bool,
    pub kick: bool,
    pub ban: bool,
    pub change_roles: bool,
    pub change_settings: bool,
    pub manage_channels: bool,
    pub join_call: bool,
    pub enable_encryption: bool,
    pub pin: bool,
    /// Mention the entire room.
    pub mention_everyone: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyMode {
    All,
    MentionsOnly,
    Muted,
}

/// How much history a new participant can read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryAccess {
    /// Entire history for current members.
    Everything,
    SinceInvited,
    SinceJoined,
    /// Entire history, including for people outside the room.
    Anyone,
}

/// Only catalog colors can be displayed. User text stays on a theme surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfilePalette {
    #[default]
    Sun,
    Lagoon,
    Plum,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileDecoration {
    #[default]
    None,
    Flower,
    Wave,
    Spark,
}

/// Profile-specific limits apply to both upload and download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProfileSlot {
    AvatarGif,
    Banner,
}

impl ProfileSlot {
    /// Enforce before loading the selected file and again at the network boundary.
    pub const MAX_BYTES: usize = 1024 * 1024;
}

/// Bounded, decoded BGRA data. Only the card may animate it.
#[derive(Clone, PartialEq)]
pub struct ProfileFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
    pub delay_ms: u32,
}

impl std::fmt::Debug for ProfileFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProfileFrame")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

/// Plain text and catalog selections. A decoration never confers a role.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileStyle {
    pub bio: Arc<str>,
    pub cover: ProfileCover,
    pub palette: ProfilePalette,
    pub gradient: bool,
    pub decoration: ProfileDecoration,
    pub fields: Arc<[Arc<str>]>,
    pub avatar_gif: Option<ProfileMediaId>,
    pub banner: Option<ProfileMediaId>,
}

impl ProfileStyle {
    pub const BIO_LIMIT: usize = 160;
    pub const FIELD_LIMIT: usize = 48;
    pub const MAX_FIELDS: usize = 2;

    pub fn valid(&self) -> bool {
        Self::valid_text(&self.bio)
            && self.fields.len() <= Self::MAX_FIELDS
            && self.fields.iter().all(|s| Self::valid_field(s))
    }

    pub fn valid_field(value: &str) -> bool {
        !value.trim().is_empty()
            && value.chars().take(Self::FIELD_LIMIT + 1).count() <= Self::FIELD_LIMIT
            && Self::valid_text(value)
    }

    /// Profile text is displayed literally, with no markup or style interpretation.
    pub fn valid_text(value: &str) -> bool {
        Self::valid_bio(value) && !value.contains(['<', '>'])
    }

    /// Count Unicode scalars. Exclude control and bidirectional override characters.
    pub fn valid_bio(bio: &str) -> bool {
        bio.len() <= 4 * Self::BIO_LIMIT
            && bio.chars().count() <= Self::BIO_LIMIT
            && !bio.chars().any(disguises_text)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfileCover {
    #[default]
    Auto,
    Rooftops,
    Ocean,
    Forest,
    Festival,
}

impl ProfileCover {
    pub const ALL: [Self; 5] = [Self::Auto, Self::Rooftops, Self::Ocean, Self::Forest, Self::Festival];
}

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub person: Person,
    pub style: ProfileStyle,
    pub presence: Presence,
    pub status: Option<Arc<str>>,
    pub ignored: bool,
    /// This account verified the other person's identity.
    pub verified: bool,
    pub shared_rooms: Arc<[RoomId]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Community {
    pub id: RoomId,
    pub name: Arc<str>,
    pub topic: Option<Arc<str>>,
    pub avatar: Option<MediaId>,
    pub membership: Membership,
    pub access: Option<Access>,
    pub member_count: u32,
    pub permissions: Permissions,
    /// Ordered by the community's administrators.
    pub categories: Arc<[Category]>,
}

impl Community {
    /// Whether any category lists this channel.
    pub fn has_channel(&self, id: &RoomId) -> bool {
        self.categories.iter().any(|category| category.channels.iter().any(|channel| channel.id == *id))
    }
}

/// Administrative changes to the existing Matrix Space hierarchy. A missing
/// category means the community itself. No action recreates a room.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpaceChange {
    /// Move the later of two siblings ahead of the earlier one. The IDs
    /// represent the order seen by the administrator at click time.
    PlaceBefore {
        category: Option<RoomId>,
        later: RoomId,
        earlier: RoomId,
    },
    MoveChannel {
        channel: RoomId,
        from: Option<RoomId>,
        to: Option<RoomId>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    /// `None` groups uncategorized channels.
    pub id: Option<RoomId>,
    pub name: Arc<str>,
    pub channels: Arc<[Channel]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub id: RoomId,
    pub name: Arc<str>,
    pub kind: ChannelKind,
    pub access: ChannelAccess,
    pub restricted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelKind {
    Text,
    Announcements,
    Voice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelAccess {
    /// See the [`Room`] with the corresponding ID for details.
    Joined,
    CanJoin,
    CanRequest,
    Requested,
    /// Visible to this account, but an invitation is required.
    NeedsInvite,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub person: Person,
    pub role: Role,
    pub presence: Presence,
    pub state: MemberState,
    /// This account can moderate this member in the room.
    pub can_moderate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberState {
    Joined,
    Requesting,
    Invited,
    Banned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Member,
    Moderator,
    Admin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Community members can join.
    Community,
    InviteOnly,
    /// People can ask a moderator to send an invitation.
    Request,
    Public,
}

/// Optional initial rooms for a newly created community.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultChannels {
    pub general: Arc<str>,
    pub announcements: Arc<str>,
    pub voice: Arc<str>,
}

impl Default for DefaultChannels {
    fn default() -> Self {
        Self { general: "general".into(), announcements: "announcements".into(), voice: "Voice room".into() }
    }
}

/// The account provider's public directory, with an opaque pagination token.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryPage {
    pub items: Arc<[DirectoryRoom]>,
    pub next: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirectoryRoom {
    pub id: RoomId,
    pub name: Arc<str>,
    pub topic: Arc<str>,
    pub alias: Option<Arc<str>>,
    pub members: u32,
    pub space: bool,
    pub action: DirectoryAction,
}

/// Membership is a snapshot. Recheck it before cancelling or declining a knock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DirectoryAction {
    Open,
    Join,
    RequestInvite,
    Requested,
    Unavailable,
}

/// Visibility and aliases on the current account's homeserver. Neither controls
/// the room's join rules. No changes are applied on inspection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoomDirectory {
    pub server: Arc<str>,
    pub listed: bool,
    pub primary: Option<Arc<str>>,
    /// Local addresses. None if the provider did not return the list.
    pub aliases: Option<Arc<[LocalAlias]>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalAlias {
    pub address: Arc<str>,
    /// Existing alternate addresses from the room's canonical alias event.
    /// Keep these mappings intact when updating the primary address.
    pub alternate: bool,
}

/// An explicit action for a group, channel or community administrator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectoryChange {
    Inspect,
    SetListed(bool),
    /// Resolve the address again before copying it. Returns `Outcome::Link`.
    CopyAlias(Arc<str>),
    /// Local part only. The server name always comes from the signed-in account.
    AddAlias(Arc<str>),
    /// Make an existing local alias primary, or stop advertising that exact alias.
    SetPrimary {
        address: Arc<str>,
        primary: bool,
    },
    /// Only remove an unadvertised address that still resolves to this room.
    RemoveAlias(Arc<str>),
}

/// A short, portable subset for newly created addresses. Existing foreign
/// addresses may use other characters and are still displayed.
pub fn valid_alias_name(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_' | b'.'))
        && value.bytes().any(|c| c.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::ChatList;

    #[test]
    fn chat_list_names_round_trip_without_truncation_or_control_characters() {
        for name in ["", " ", " Personal", "Ball ", "\nBall", "a\u{202e}b", &"ç".repeat(33)] {
            assert!(ChatList::new(name).is_none(), "{name:?}");
        }
        for label in ["Família 🏡", "Study.group", "猫", &"💚".repeat(32)] {
            assert_eq!(ChatList::new(label).unwrap().name(), label);
        }
    }
}

#[cfg(test)]
mod nickname_tests {
    use super::RoomNickname;

    #[test]
    fn validate_names_before_publishing_membership() {
        for s in ["", "   ", "\u{200b}", "one\ntwo", "one\u{202e}two", &"é".repeat(65)] {
            assert!(RoomNickname::new(s).is_none());
        }
        assert!(RoomNickname::new(&"あ".repeat(64)).is_some());
        assert_eq!(RoomNickname::new(" Érika 🌱 ").unwrap().as_str(), "Érika 🌱");
    }
}
