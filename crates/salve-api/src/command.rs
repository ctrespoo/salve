use crate::*;
use std::sync::Arc;

/// Upper bound for one multi-message action.
pub const MAX_SELECTION: usize = 32;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    // Provider discovery returns `Outcome::Provider`.
    DiscoverProvider {
        server: Arc<str>,
    },
    SignInWithPassword {
        server: Arc<str>,
        user: Arc<str>,
        password: Secret,
    },
    /// Open the provider's page. Set `register` to request account creation.
    SignInWithBrowser {
        server: Arc<str>,
        register: bool,
    },
    Register {
        server: Arc<str>,
        user: Arc<str>,
        password: Secret,
        token: Option<Arc<str>>,
    },
    CancelSignIn,
    SignOut,
    /// Apply local privacy settings immediately, including during background sync.
    SetChatPrivacy(ChatPrivacy),
    SetSocialSharing(SocialSharing),
    /// Empty targets stop renewals. Background devices also stop responding.
    SocialFocus {
        foreground: bool,
        targets: Arc<[SocialTarget]>,
    },
    /// Remember the availability on this installation. The status message
    /// belongs to the current Matrix presence, not the saved profile.
    SetPresence {
        mode: Availability,
        status: Option<Arc<str>>,
    },

    SetDisplayName(Arc<str>),
    /// Fetch this account's decorations only when editing the public profile.
    LoadProfileStyle,
    /// Public edits never fall back to a different audience.
    SetProfileStyle(ProfileStyle),
    LoadDeviceStyle,
    SetDeviceStyle(ProfileStyle),
    /// Upload only after explaining that the underlying media can be redistributed.
    UploadProfileImage {
        slot: ProfileSlot,
        file: Upload,
    },
    LoadProfileImage {
        slot: ProfileSlot,
        id: ProfileMediaId,
    },
    SetAvatar(Option<Upload>),
    RenameDevice {
        device: DeviceId,
        name: Arc<str>,
    },

    /// Refresh sessions and recovery status after using a provider's website.
    RefreshSecurity,
    /// Revoke another session owned by this Matrix account. Call with no
    /// password first. Only submit one after DevicePasswordRequired.
    SignOutDevice {
        device: DeviceId,
        password: Option<Secret>,
    },
    StartVerification {
        with: VerificationTarget,
    },
    AcceptVerification(VerificationId),
    ConfirmVerification {
        id: VerificationId,
        matches: bool,
    },
    CancelVerification(VerificationId),
    /// Returns `Outcome::RecoveryKey`. The UI shows the recovery key once.
    EnableRecovery,
    Recover {
        key: Secret,
    },

    /// Returns `Outcome::People`.
    FindPeople {
        query: Arc<str>,
    },
    /// Open a direct chat or create one. Supplying this account's own user ID
    /// opens its encrypted notes. Returns `Outcome::Room`.
    StartDirect(UserId),
    CreateGroup {
        name: Arc<str>,
        avatar: Option<Upload>,
        invite: Vec<UserId>,
    },
    CreateCommunity {
        name: Arc<str>,
        avatar: Option<Upload>,
        /// Names in the UI language at the time the community is created.
        default_channels: Option<DefaultChannels>,
    },
    OrganizeSpace {
        community: RoomId,
        change: SpaceChange,
    },
    CreateCategory {
        community: RoomId,
        name: Arc<str>,
    },
    CreateChannel {
        community: RoomId,
        category: Option<RoomId>,
        name: Arc<str>,
        kind: ChannelKind,
        access: Access,
    },
    Join(RoomId),
    /// Accepts `#room:server`, a room ID or a Matrix link.
    JoinByAddress(Arc<str>),
    /// Search the account provider's room directory, including Matrix Spaces.
    /// An empty query lists rooms in the order chosen by the provider.
    BrowseDirectory {
        query: Arc<str>,
        from: Option<Arc<str>>,
    },
    /// Inspect or explicitly update a room's entry on the account's homeserver.
    /// Returns `Outcome::RoomDirectory`, or `Outcome::Link` for an address copy.
    ManageDirectory {
        room: RoomId,
        change: DirectoryChange,
    },
    /// Send or withdraw a Matrix knock without joining the room.
    SetInviteRequest {
        room: RoomId,
        requested: bool,
    },
    /// Approve or decline a pending request after checking the current membership.
    RespondToRequest {
        room: RoomId,
        user: UserId,
        accept: bool,
    },
    Leave(RoomId),
    /// Returns `Outcome::Link`.
    MakeInviteLink(RoomId),
    Invite {
        room: RoomId,
        users: Vec<UserId>,
    },
    UpdateRoom {
        room: RoomId,
        name: Option<Arc<str>>,
        topic: Option<Arc<str>>,
        access: Option<Access>,
    },
    SetRoomAvatar {
        room: RoomId,
        image: Option<Upload>,
    },
    /// Enabling encryption is irreversible. Ask for confirmation first.
    EnableEncryption(RoomId),
    SetHistoryAccess {
        room: RoomId,
        history: HistoryAccess,
    },
    /// Publish our display name to a single group or channel.
    SetRoomNickname {
        room: RoomId,
        name: RoomNickname,
    },
    /// Manage the account's Salve content push rules.
    KeywordAlerts(KeywordChange),
    SetNotifications {
        room: RoomId,
        mode: NotifyMode,
    },
    SetFavourite {
        room: RoomId,
        favourite: bool,
    },
    /// Keep a joined chat out of the inbox on this account's Salve devices.
    /// Notification mode and favourite status remain independent.
    SetArchived {
        room: RoomId,
        archived: bool,
    },
    /// Keep a conversation above unpinned chats on this account's devices.
    SetChatPinned {
        room: RoomId,
        pinned: bool,
    },
    /// Update only the changed memberships, preserving other devices' edits.
    /// Providers apply each tag independently. The operation can be retried.
    EditChatList {
        list: ChatList,
        add: Vec<RoomId>,
        remove: Vec<RoomId>,
    },
    SetUnread {
        room: RoomId,
        unread: bool,
    },
    /// Report an event, or the whole room when `event` is absent, to the provider's moderators.
    Report {
        room: RoomId,
        event: Option<EventId>,
        reason: Arc<str>,
    },
    /// Hide messages from ignored users and update `Event::Ignored`.
    SetIgnored {
        user: UserId,
        ignored: bool,
    },
    /// Store or remove a Matrix ID in the account's private contact list.
    /// This neither starts a conversation nor notifies the other account.
    SetContact {
        user: UserId,
        saved: bool,
    },
    /// Returns `Outcome::Profile`.
    LoadProfile(UserId),
    /// Subscribe to `Event::Members` for this room.
    WatchMembers(RoomId),
    /// Only the currently visible community card. None releases the subscription.
    WatchRecognition(Option<CommunityMember>),
    UpdateRecognition {
        member: CommunityMember,
        expected: Arc<Recognition>,
        change: RecognitionChange,
    },
    UnwatchMembers(RoomId),
    SetRole {
        room: RoomId,
        user: UserId,
        role: Role,
    },
    Kick {
        room: RoomId,
        user: UserId,
        reason: Option<Arc<str>>,
    },
    Ban {
        room: RoomId,
        user: UserId,
        reason: Option<Arc<str>>,
    },
    Unban {
        room: RoomId,
        user: UserId,
    },

    /// Restore the local drafts for the current account's joined rooms.
    LoadTextDrafts,
    /// Save an unsent message on this device. An empty body clears the draft.
    SaveTextDraft(TextDraft),
    /// Subscribe to `Event::Timeline` for this room.
    OpenTimeline(RoomId),
    CloseTimeline(RoomId),
    /// Fetch a page of threads from the active room in last-reply order.
    ListThreads {
        room: RoomId,
        filter: ThreadFilter,
        from: Option<Arc<str>>,
    },
    /// Keep the main timeline open and follow one discussion alongside it.
    OpenThread(ThreadId),
    LoadThreadHistory(ThreadId),
    CloseThread(ThreadId),
    /// Queue a text reply only while this exact discussion is selected.
    ReplyInThread {
        thread: ThreadId,
        text: Arc<str>,
    },
    /// Advance only the receipt of the visible thread.
    ReadThread {
        thread: ThreadId,
        event: EventId,
    },
    LoadOlder(RoomId),
    /// Only applies to a timeline focused on earlier history.
    LoadNewer(RoomId),
    /// Focus the open timeline on a message and its surrounding events.
    FocusMessage {
        room: RoomId,
        event: EventId,
    },
    /// Return to the live end of the conversation.
    FocusLatest(RoomId),
    /// Search from newest to oldest. Pass `from` to continue. Returns `Outcome::Messages`.
    SearchMessages {
        room: RoomId,
        query: Arc<str>,
        from: Option<Arc<str>>,
    },
    /// Search conversations on this device without transmitting the query.
    FindMessages(FindRequest),
    /// Search backwards for shared media, files, voice notes or links.
    /// Pass the previous `FoundMessages::next` to continue the same scan.
    BrowseShared {
        room: RoomId,
        filter: SharedFilter,
        from: Option<Arc<str>>,
    },
    /// Resolve room pins into `Outcome::Messages`.
    LoadPinned(RoomId),
    /// Locate the first visible message on or after an absolute instant.
    /// The homeserver receives the room and timestamp, never a text query.
    FindByDate {
        room: RoomId,
        timestamp_ms: u64,
    },
    /// Get recent notifications, newest first. No rooms are marked as read.
    LoadActivity {
        from: Option<Arc<str>>,
    },
    /// Resolve private bookmarks in this room, most recently saved first.
    LoadBookmarks {
        room: RoomId,
        from: Option<Arc<str>>,
    },
    /// Update the references together in a single room account data event.
    SetBookmarks {
        room: RoomId,
        events: Vec<EventId>,
        saved: bool,
    },
    SetPinned {
        room: RoomId,
        event: EventId,
        pinned: bool,
    },
    /// Returns `Outcome::Link`.
    MakeMessageLink {
        room: RoomId,
        event: EventId,
    },
    /// Validate the whole selection, then forward in source timeline order.
    /// Returns `Outcome::PartialForward` if only some sends are confirmed.
    Forward {
        from: RoomId,
        messages: Vec<MessageId>,
        to: Vec<RoomId>,
    },
    MarkRead(RoomId),
    /// Mark only up to the displayed event, even if newer messages arrive during the request.
    ReadThrough {
        room: RoomId,
        event: EventId,
    },
    SetTyping {
        room: RoomId,
        typing: bool,
    },
    // Sending completes once the local echo appears in `Event::Timeline`. Track subsequent progress through
    // `Delivery`.
    /// Create a Matrix poll with a plain-text fallback in the room.
    CreatePoll {
        room: RoomId,
        poll: NewPoll,
    },
    /// Replace the current ballot. An empty list withdraws the vote.
    Vote {
        room: RoomId,
        event: EventId,
        answers: Vec<Arc<str>>,
    },
    /// Close an existing poll authored by this account.
    EndPoll {
        room: RoomId,
        event: EventId,
        fallback: Arc<str>,
    },
    SendText {
        room: RoomId,
        text: Arc<str>,
        mentions: Mentions,
        reply_to: Option<EventId>,
    },
    /// A Matrix `m.emote` action. The text contains the action without the
    /// slash command or the sender's name.
    SendEmote {
        room: RoomId,
        text: Arc<str>,
        mentions: Mentions,
        reply_to: Option<EventId>,
    },
    /// A one-time Matrix location message, sent only after reviewing the point.
    SendLocation {
        room: RoomId,
        place: Place,
        reply_to: Option<EventId>,
    },
    SendFile {
        room: RoomId,
        file: Upload,
        caption: Option<Arc<str>>,
        reply_to: Option<EventId>,
    },
    /// Read sticker packs available in this room from the synced state.
    LoadStickerPacks(RoomId),
    /// Change which rooms can use a pack on this account's devices.
    SetStickerPackEnabled {
        room: RoomId,
        pack: StickerPackId,
        enabled: bool,
    },
    SendSticker {
        room: RoomId,
        source: StickerSource,
        reply_to: Option<EventId>,
    },
    SendVoice {
        room: RoomId,
        recording: Recording,
        reply_to: Option<EventId>,
    },
    // Edits, deletions, reactions and forwards wait for server acknowledgement. A rejection rolls back the
    // change and fails the request. Offline requests wait for connectivity.
    EditMessage {
        room: RoomId,
        message: MessageId,
        text: Arc<str>,
        mentions: Mentions,
    },
    DeleteMessage {
        room: RoomId,
        message: MessageId,
        reason: Option<Arc<str>>,
    },
    ToggleReaction {
        room: RoomId,
        message: MessageId,
        key: Arc<str>,
    },
    RetrySend {
        room: RoomId,
        message: MessageId,
    },
    DiscardFailed {
        room: RoomId,
        message: MessageId,
    },
    /// Returns `Outcome::Media`.
    LoadMedia(MediaId),

    /// Set `ring` to alert other participants. Joining a voice channel is silent.
    JoinCall {
        room: RoomId,
        ring: bool,
        microphone: bool,
        camera: bool,
    },
    LeaveCall,
    DeclineCall(RoomId),
    SetMicrophone(bool),
    /// Update current and future microphone capture without requesting access or changing mute.
    SetMicrophoneProcessing(MicrophoneProcessing),
    /// Momentary microphone use in a connected, muted call. Never carries over
    /// to another room, to a reconnect or across a deafen/undeafen cycle.
    PushToTalk {
        room: RoomId,
        pressed: bool,
    },
    SetCamera(bool),
    /// Mute all incoming call audio.
    SetDeafened(bool),
    RefreshShareSources,
    /// `source` is `None` for the system picker. Always require an explicit user gesture.
    StartShare {
        source: Option<ShareSourceId>,
        audio: ShareAudio,
    },
    StopShare,
    Watch(TrackId),
    StopWatching,
    SetParticipantVolume {
        user: UserId,
        percent: u16,
    },
    SetShareVolume {
        track: TrackId,
        percent: u16,
    },
    RefreshMediaDevices,
    SelectMicrophone(Option<MediaDeviceId>),
    SelectSpeaker(Option<MediaDeviceId>),
    SelectCamera(Option<MediaDeviceId>),
}

/// Mentions in the body. People appear as `@name`. The localized room mention maps to `@room`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mentions {
    pub people: Vec<Person>,
    pub everyone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerificationTarget {
    /// Another device signed in to this account.
    OwnDevices,
    User(UserId),
}

/// Text omitted from debug output.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Arc<str>);

impl Secret {
    pub fn new(value: impl Into<Arc<str>>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Clone, PartialEq)]
pub struct Upload {
    pub file_name: Arc<str>,
    pub mime: Arc<str>,
    pub bytes: Arc<[u8]>,
}

impl std::fmt::Debug for Upload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Upload({}, {} bytes)", self.mime, self.bytes.len())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub audio: Upload,
    pub duration_ms: u64,
    /// Up to 100 amplitude samples in the range 0–255.
    pub waveform: Arc<[u8]>,
}

/// Device-local unsent text. Matrix event IDs remain valid when a timeline
/// closes, unlike transient message IDs. Omit private text from debug output.
#[derive(Clone, PartialEq, Eq)]
pub struct TextDraft {
    pub room: RoomId,
    pub text: Arc<str>,
    pub reply_to: Option<EventId>,
}

impl std::fmt::Debug for TextDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextDraft").finish_non_exhaustive()
    }
}
