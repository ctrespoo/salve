use std::{fmt, sync::Arc};

macro_rules! text_id {
    ($($(#[$doc:meta])* $name:ident),+ $(,)?) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(Arc<str>);

        impl $name {
            pub fn new(value: impl Into<Arc<str>>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )+};
}

text_id!(
    /// Matrix user ID in `@name:server` form.
    UserId,
    /// Matrix room ID. Communities are Matrix Spaces and use room IDs too.
    RoomId,
    /// Device signed in to an account.
    DeviceId,
    /// Timeline item ID, stable from local echo through server acknowledgement.
    MessageId,
    /// ID of an event accepted by the homeserver. Valid across devices and in permalinks.
    EventId,
    /// Opaque handle for media the core can download and decrypt if needed.
    MediaId,
    /// Validated Matrix profile media reference. Core revalidates on every use.
    ProfileMediaId,
    /// Camera or screen video track in a call.
    TrackId,
    /// Available screen or window for sharing.
    ShareSourceId,
    /// Microphone, playback device or camera.
    MediaDeviceId,
    /// Ongoing device verification.
    VerificationId,
);

impl std::borrow::Borrow<str> for RoomId {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

/// Correlates a request with its [`crate::Event::Finished`] reply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RequestId(pub u64);

/// A short-lived local notification handle. Zero indicates no activation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NotificationId(std::num::NonZeroU32);

impl NotificationId {
    pub const FIRST: Self = Self(std::num::NonZeroU32::MIN);

    pub fn new(value: u32) -> Option<Self> {
        std::num::NonZeroU32::new(value).map(Self)
    }

    pub fn get(self) -> u32 {
        self.0.get()
    }
}
