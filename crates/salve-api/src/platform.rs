use crate::{Failure, FailureKind, MediaDeviceId, NotificationId, Recording, Upload};
use std::{future::Future, path::PathBuf, pin::Pin, rc::Rc, sync::Arc};

/// A future that runs on the UI thread.
pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

/// Device-local choices applied before the first sync, including a restored session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChatPrivacy {
    /// Use m.read for direct conversations. All other rooms use m.read.private.
    pub public_read: bool,
    /// Send private delivery acknowledgements to a direct chat partner's devices.
    pub acknowledge_delivery: bool,
    /// Share typing notifications with joined rooms.
    pub show_typing: bool,
}

impl Default for ChatPrivacy {
    fn default() -> Self {
        Self { public_read: true, acknowledge_delivery: true, show_typing: true }
    }
}

/// Only the aggregate count may appear outside the app. Pausing notifications
/// clears the counter and makes the tray's resume action available.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppBadge {
    #[default]
    Clear,
    Unread(std::num::NonZeroU32),
    Paused,
}

impl AppBadge {
    pub fn count(self) -> u32 {
        match self {
            Self::Unread(n) => n.get(),
            Self::Clear | Self::Paused => 0,
        }
    }
}

/// Installation and static storage are independent options on the Web.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebApp {
    pub install: Install,
    pub offline: OfflineCopy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Install {
    BrowserMenu,
    Prompt,
    Installed,
}

/// State of the optional copy of the client files, separate from Matrix storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OfflineCopy {
    Unavailable,
    Off,
    Preparing,
    Ready,
    UpdateReady,
    Failed,
}

/// Services provided by each operating system and the browser.
pub trait Platform {
    fn kind(&self) -> PlatformKind;

    /// Absolute URL of this distribution's Web client, without session data.
    fn web_client_url(&self) -> Option<String> {
        None
    }

    /// Consume a room link from the launch URL. The UI must ask before joining.
    fn take_launch_link(&self) -> Option<String> {
        None
    }

    /// Request a single approximate position after explicit user interaction.
    /// The device permission or fix can be unavailable. Never send on completion.
    fn locate_once(&self) -> LocalFuture<Option<crate::GeoPoint>> {
        Box::pin(std::future::ready(None))
    }

    fn supports_location(&self) -> bool {
        false
    }

    /// Number of temporary screens the system Back button can close before exiting.
    fn set_back_steps(&self, _depth: u8) {}

    /// Consume one system Back action, leaving navigation and draft handling to the UI.
    fn take_back_request(&self) -> bool {
        false
    }

    /// True on static hosts where credentials must be entered only at the provider.
    fn external_login_only(&self) -> bool {
        false
    }

    /// Browser installation status. Native applications return None.
    fn web_app(&self) -> Option<WebApp> {
        None
    }

    /// Ask the browser to display its own installation confirmation.
    fn install_app(&self) {}

    /// Save or remove this site's offline client files. Preserves Matrix data.
    fn set_offline_copy(&self, _enabled: bool) {}

    /// Version displayed in About Salve.
    fn version(&self) -> &str;

    /// Device preferences available before sign-in.
    fn read_setting(&self, key: &str) -> Option<String>;
    /// Return false if the setting could not be saved for the next launch.
    fn write_setting(&self, key: &str, value: &str) -> bool;

    /// Use the same preferences for the sync worker and the interface.
    fn chat_privacy(&self) -> ChatPrivacy {
        ChatPrivacy {
            public_read: self.read_setting("public_read").as_deref() != Some("0"),
            acknowledge_delivery: self.read_setting("acknowledge_delivery").as_deref() != Some("0"),
            show_typing: self.read_setting("show_typing").as_deref() != Some("0"),
        }
    }

    /// Set the installed app or notification area indicator, if available.
    fn set_app_badge(&self, _badge: AppBadge) {}

    /// Consume one request to pause or resume alerts from the system tray.
    fn take_quiet_toggle(&self) -> bool {
        false
    }

    /// None if the host cannot keep a visible notification icon.
    fn tray_enabled(&self) -> Option<bool> {
        None
    }
    /// Return true only after applying the requested preference.
    fn set_tray_enabled(&self, _enabled: bool) -> bool {
        false
    }
    /// Return false when the caller should close the window normally.
    fn hide_to_tray(&self) -> bool {
        false
    }

    /// None when startup is unsupported or managed by another installation.
    fn startup_enabled(&self) -> Option<bool> {
        None
    }
    /// Enable or disable per-user startup after an explicit user action.
    fn set_startup_enabled(&self, _enabled: bool) -> bool {
        false
    }

    /// Browsers require permission before the app can show alerts.
    fn notification_permission(&self) -> NotificationPermission {
        NotificationPermission::Granted
    }
    /// Invoke directly from the action that requests notifications.
    fn request_notifications(&self) {}

    fn open_url(&self, url: &str);

    /// Whether the host offers a share sheet for links.
    fn can_share_link(&self) -> bool {
        false
    }

    /// Open the share sheet during a user gesture. Return false if it could
    /// not be opened. Dismissal is normal and never implies delivery.
    fn try_share_link(&self, _link: &str) -> LocalFuture<bool> {
        Box::pin(std::future::ready(false))
    }

    /// Invoke during the gesture that opened the picker. Cancellation returns an empty list.
    fn pick_files(&self, filter: FileFilter, multiple: bool) -> LocalFuture<Result<Vec<Upload>, Failure>>;
    /// Files dropped onto the window or pasted as paths on Windows.
    fn read_files(&self, paths: Vec<PathBuf>) -> LocalFuture<Result<Vec<Upload>, Failure>>;
    fn save_file(&self, file: Upload) -> LocalFuture<Result<(), Failure>>;

    /// Play an application sound. [`Platform::stop_sound`] stops a loop.
    fn play_sound(&self, sound: Sound);
    fn stop_sound(&self, sound: Sound);
    /// Output for sounds and media. `None` follows the system default.
    fn set_output_device(&self, device: Option<&MediaDeviceId>);

    /// Play one received voice message or video at a time.
    fn player(&self) -> Rc<dyn Player>;
    /// Record from `microphone`. `None`, or a device that is gone, means the system default.
    fn start_recording(
        &self,
        microphone: Option<&MediaDeviceId>,
        processing: crate::MicrophoneProcessing,
    ) -> LocalFuture<Result<Box<dyn Recorder>, Failure>>;
    /// Invalidate an outstanding permission prompt. A late grant must not start a capture.
    /// Platforms that request access synchronously have no prompt to invalidate.
    fn cancel_recording_request(&self) {}

    /// System notification. Clicking it brings the window to the foreground.
    fn notify(&self, id: NotificationId, title: &str, body: &str);
    /// Return the latest clicked notification at most once.
    fn take_notification(&self) -> Option<NotificationId> {
        None
    }
    /// Dismiss retained notifications and forget pending clicks at sign-out.
    fn clear_notifications(&self) {}

    /// Local offset from UTC at the given instant.
    fn utc_offset_minutes(&self, timestamp_ms: i64) -> i32;
    fn now_ms(&self) -> i64;
    fn system_prefers_dark(&self) -> Option<bool>;

    /// Windows installer URL. `None` in the installed app.
    fn windows_download_url(&self) -> Option<String>;

    /// `None` when updates are managed by the store or the server.
    fn updater(&self) -> Option<Rc<dyn Updater>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformKind {
    Windows,
    Web,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileFilter {
    Any,
    Images,
    ImagesAndVideos,
    Profile(crate::ProfileSlot),
    Badge,
    /// Request one photo from the outward-facing camera or system image picker.
    Camera,
}

impl FileFilter {
    /// Apply before reading the file into memory, including in the browser.
    pub fn image_limit(self) -> Option<usize> {
        match self {
            Self::Profile(_) => Some(crate::ProfileSlot::MAX_BYTES),
            Self::Badge => Some(crate::BadgeDesign::MAX_IMAGE_BYTES),
            Self::Any | Self::Images | Self::ImagesAndVideos | Self::Camera => None,
        }
    }
}

/// A single selection or draft must fit in memory before upload starts.
/// The provider's separate per-file limit is enforced when sending.
pub struct AttachmentBudget {
    max_bytes: u64,
    remaining: u64,
    files: usize,
}

impl AttachmentBudget {
    pub const MAX_FILES: usize = 32;

    pub const fn new(platform: PlatformKind) -> Self {
        let max_bytes = match platform {
            PlatformKind::Windows => 512 * 1024 * 1024,
            PlatformKind::Web => 200 * 1024 * 1024,
        };
        Self { max_bytes, remaining: max_bytes, files: 0 }
    }

    pub const fn remaining(&self) -> u64 {
        self.remaining
    }

    pub const fn exceeded(&self) -> FailureKind {
        FailureKind::AttachmentLimit { max_files: Self::MAX_FILES, max_bytes: self.max_bytes }
    }

    /// Check each size before reading. A rejected file leaves the budget unchanged.
    pub fn include(&mut self, bytes: u64) -> Result<(), FailureKind> {
        if self.files >= Self::MAX_FILES || bytes > self.remaining {
            return Err(self.exceeded());
        }
        self.files += 1;
        self.remaining -= bytes;
        Ok(())
    }
}

/// Sound files live in `design/sounds`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sound {
    Message,
    IncomingCall,
    Calling,
    JoinRoom,
    LeaveRoom,
    MicrophoneOn,
    MicrophoneOff,
    ShareStarted,
    ShareEnded,
    /// Stopped listening to the call.
    Deafened,
    Undeafened,
    /// Lost the call connection.
    Disconnected,
}

impl Sound {
    /// Whether a cue should loop until the corresponding call changes state.
    pub const fn repeats(self) -> bool {
        matches!(self, Self::IncomingCall | Self::Calling)
    }
}

pub trait Recorder {
    /// Current amplitude from 0 to 1.
    fn level(&self) -> f32;
    /// Excludes time spent paused.
    fn elapsed_ms(&self) -> u64;
    fn paused(&self) -> bool;
    fn pause(&self);
    fn resume(&self);
    /// Preview the current recording before sending. Call while paused.
    fn preview(&self) -> LocalFuture<Result<Recording, Failure>>;
    fn finish(self: Box<Self>) -> LocalFuture<Result<Recording, Failure>>;
    fn cancel(self: Box<Self>);
}

pub trait Player {
    /// Replace the current playback.
    fn play_audio(&self, id: &str, mime: &str, bytes: Arc<[u8]>, from_ms: u64);
    /// Show the video in a platform player.
    fn open_video(&self, id: &str, mime: &str, bytes: Arc<[u8]>);
    fn pause(&self);
    /// Continue a paused voice note without another network request.
    fn resume(&self);
    /// Release loaded audio and dismiss any in-app video.
    fn stop(&self);
    /// Playback rate for current and subsequent media without changing pitch. 1.0 is the original speed.
    fn set_speed(&self, speed: f32);
    fn status(&self) -> Option<PlayerStatus>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayerState {
    Playing,
    Paused,
    Ended,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerStatus {
    pub id: Arc<str>,
    pub state: PlayerState,
    pub position_ms: u64,
}

/// Automatic updates for the installed app.
pub trait Updater {
    fn state(&self) -> UpdateState;
    fn check(&self);
    /// Close, update and reopen. Only applies in [`UpdateState::Ready`].
    fn restart_and_apply(&self);
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    /// Development build or uninstalled copy.
    Disabled,
    UpToDate,
    Checking,
    Downloading {
        version: Arc<str>,
        percent: u8,
    },
    /// Downloaded and verified. Will be applied on restart.
    Ready {
        version: Arc<str>,
        notes: Option<Arc<str>>,
    },
    Failed(Failure),
}

/// Availability of system notifications in the current runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotificationPermission {
    Granted,
    Prompt,
    Denied,
    Unavailable,
}

#[cfg(test)]
mod attachment_tests {
    use super::*;

    #[test]
    fn count_and_total_fit_before_the_first_read() {
        for platform in [PlatformKind::Windows, PlatformKind::Web] {
            let mut budget = AttachmentBudget::new(platform);
            let limit = budget.remaining();
            assert_eq!(budget.include(u64::MAX), Err(budget.exceeded()));
            budget.include(limit - 1).unwrap();
            assert_eq!(budget.include(2), Err(budget.exceeded()));
            budget.include(1).unwrap();
            for _ in 2..AttachmentBudget::MAX_FILES {
                budget.include(0).unwrap();
            }
            assert_eq!(budget.include(0), Err(budget.exceeded()));
        }
    }
}
