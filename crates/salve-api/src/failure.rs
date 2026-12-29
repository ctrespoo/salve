use std::sync::Arc;
use thiserror::Error;

/// A failure the UI can localize. `detail` is reserved for diagnostics.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{kind:?}: {detail}")]
pub struct Failure {
    pub kind: FailureKind,
    pub detail: Arc<str>,
}

impl Failure {
    pub fn new(kind: FailureKind, detail: impl Into<Arc<str>>) -> Self {
        Self { kind, detail: detail.into() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FailureKind {
    Offline,
    ProviderNotFound,
    /// The address is unsafe for sending Matrix credentials.
    InvalidProviderUrl,
    /// The provider lacks a required capability, such as modern sync.
    ProviderUnsupported,
    WrongCredentials,
    /// This action requires account management at the identity provider.
    ManageAtProvider,
    AccountDisabled,
    UserNameTaken,
    AliasTaken,
    InvalidAlias,
    InvalidUserName,
    WeakPassword,
    RegistrationClosed,
    RegistrationTokenInvalid,
    SessionExpired,
    Cancelled,
    RateLimited {
        retry_after_secs: Option<u32>,
    },
    PermissionDenied,
    /// The requested change no longer matches the Matrix hierarchy.
    SpaceChanged,
    /// The destination was added but the move may need to be resumed.
    SpaceMoveIncomplete,
    ContactLimit {
        limit: usize,
    },
    BookmarkLimit {
        limit: usize,
    },
    NotFound,
    InvalidSticker,
    InvalidProfileImage,
    PresenceUnconfirmed,
    /// The selected files would exceed the memory or count budget for one draft.
    AttachmentLimit {
        max_files: usize,
        max_bytes: u64,
    },
    FileTooLarge {
        limit_bytes: Option<u64>,
    },
    WrongRecoveryKey,
    VerificationMismatch,
    /// The account provider does not advertise a calling service.
    CallsUnavailable,
    /// The voice recording could not be opened or decoded.
    PlaybackFailed,
    KeywordLimit,
    /// The user or system denied microphone access.
    MicrophoneDenied,
    MicrophoneProcessingUnavailable,
    CameraDenied,
    CaptureDenied,
    DeviceNotFound,
    /// The shared window was closed.
    ShareSourceClosed,
    /// Screen sharing could not resume after a connection loss.
    ShareLost,
    ConnectionLost,
    /// The server returned an error while the network remained reachable.
    ServerUnavailable,
    /// This device joined the same call from another window.
    OpenedElsewhere,
    /// Another browser tab already holds this account.
    OpenInAnotherTab,
    Storage,
    Unexpected,
}
