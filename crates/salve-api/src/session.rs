use crate::{DeviceId, Failure, MediaId, UserId, VerificationId};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum SessionState {
    /// Restoring a session saved on this device.
    Restoring,
    SignedOut {
        reason: Option<Failure>,
    },
    SigningIn,
    /// Continue in the browser. Use `url` to reopen the sign-in page.
    WaitingBrowser {
        url: Arc<str>,
    },
    SignedIn(Account),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub display_name: Arc<str>,
    pub avatar: Option<MediaId>,
    pub management: AccountManagement,
}

/// The provider controls device removal for browser-based sessions, even
/// if it does not advertise an account management page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AccountManagement {
    InApp,
    Provider { url: Option<Arc<str>> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Provider {
    pub server: Arc<str>,
    pub password: bool,
    pub browser: bool,
    pub registration: Registration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Registration {
    Unavailable,
    /// Registration happens on the provider's website.
    Browser,
    /// The user can register inside Salve.
    Form {
        needs_token: bool,
    },
    /// The provider requires extra steps such as email confirmation or a CAPTCHA.
    ExternalPage {
        url: Arc<str>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Connecting,
    /// Initial sync of this account on this device.
    Syncing,
    Online,
    Offline,
}

/// Security state of this account on the current device.
#[derive(Clone, Debug, PartialEq)]
pub struct Security {
    pub this_device_verified: bool,
    pub recovery: RecoveryState,
    pub devices: Arc<[Device]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryState {
    Unknown,
    Disabled,
    Enabled,
    /// The provider has a backup, but this device lacks the recovery key.
    Incomplete,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: DeviceId,
    pub name: Arc<str>,
    pub verified: bool,
    pub current: bool,
    pub last_seen_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Verification {
    pub id: VerificationId,
    pub user: UserId,
    pub device_name: Option<Arc<str>>,
    /// Verification between two devices of the same account.
    pub own_device: bool,
    pub step: VerificationStep,
}

#[derive(Clone, Debug, PartialEq)]
pub enum VerificationStep {
    /// Another user or device requested verification.
    Requested,
    WaitingOther,
    /// Compare the values in the original order.
    Compare(VerificationCode),
    Confirming,
    Done,
    Cancelled(Failure),
}

#[derive(Clone, Debug, PartialEq)]
pub enum VerificationCode {
    /// Emoji and its English name as defined by Matrix.
    Emoji(Arc<[(Arc<str>, Arc<str>)]>),
    Numbers([u16; 3]),
}
