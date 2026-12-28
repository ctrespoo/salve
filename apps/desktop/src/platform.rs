//! Windows implementation of [`Platform`].

use crate::{
    audio::Audio, files, media::VideoCache, notify::Notifier, recorder::MicRecorder, settings::Settings,
    system,
};
use futures_channel::mpsc::UnboundedSender;
use salve_api::{
    Failure, FileFilter, LocalFuture, MediaDeviceId, NotificationId, Platform, PlatformKind, Player,
    PlayerStatus, Recorder, Sound, Updater, Upload,
};
use std::{
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

struct DesktopPlayer {
    audio: Rc<Audio>,
    videos: VideoCache,
}

impl Player for DesktopPlayer {
    fn play_audio(&self, id: &str, mime: &str, bytes: Arc<[u8]>, from_ms: u64) {
        self.audio.play_voice(id, mime, bytes, from_ms);
    }

    fn open_video(&self, id: &str, mime: &str, bytes: Arc<[u8]>) {
        self.audio.pause_voice();
        self.videos.open(id, mime, bytes);
    }

    fn pause(&self) {
        self.audio.pause_voice();
    }

    fn resume(&self) {
        self.audio.resume_voice();
    }

    fn stop(&self) {
        self.audio.stop_voice();
    }

    fn status(&self) -> Option<PlayerStatus> {
        self.audio.voice_status()
    }

    fn set_speed(&self, speed: f32) {
        self.audio.set_speed(speed);
    }
}

pub struct Desktop {
    settings: Settings,
    startup: std::cell::Cell<Option<bool>>,
    audio: Rc<Audio>,
    player: Rc<DesktopPlayer>,
    notifier: Notifier,
    updater: Option<Rc<dyn Updater>>,
}

impl Desktop {
    /// `home` stores preferences. `cache` holds disposable data.
    pub fn new(
        home: &Path,
        cache: &Path,
        activate: UnboundedSender<()>,
        updater: Option<Rc<dyn Updater>>,
    ) -> Self {
        let audio = Rc::new(Audio::new());
        Self {
            startup: std::cell::Cell::new(crate::startup::enabled()),
            settings: Settings::load(home.join("settings.json")),
            player: Rc::new(DesktopPlayer {
                audio: Rc::clone(&audio),
                videos: VideoCache::new(cache.join("media")),
            }),
            audio,
            notifier: Notifier::new(home, activate),
            updater,
        }
    }
}

impl Platform for Desktop {
    fn kind(&self) -> PlatformKind {
        PlatformKind::Windows
    }

    fn web_client_url(&self) -> Option<String> {
        let mut url = url::Url::parse(option_env!("SALVE_PUBLIC_URL")?).ok()?;
        if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
            return None;
        }
        url.set_query(None);
        url.set_fragment(None);
        url.path_segments_mut().ok()?.pop_if_empty().push("web").push("");
        Some(url.into())
    }

    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn read_setting(&self, key: &str) -> Option<String> {
        self.settings.get(key).or_else(|| if key == "language" { system::locale() } else { None })
    }

    fn write_setting(&self, key: &str, value: &str) -> bool {
        if key == "language" {
            crate::tray::set_language(salve_i18n::Language::from_setting(Some(value)));
        }
        self.settings.set(key, value)
    }

    fn set_app_badge(&self, badge: salve_api::AppBadge) {
        crate::tray::set_badge(badge);
    }

    fn take_quiet_toggle(&self) -> bool {
        crate::tray::take_quiet_toggle()
    }

    fn tray_enabled(&self) -> Option<bool> {
        crate::tray::enabled()
    }

    fn set_tray_enabled(&self, enabled: bool) -> bool {
        if !crate::tray::set_enabled(enabled) {
            return false;
        }
        if !self.write_setting("tray", if enabled { "1" } else { "0" }) {
            crate::tray::set_enabled(!enabled);
            return false;
        }
        true
    }

    fn hide_to_tray(&self) -> bool {
        crate::tray::hide()
    }

    fn startup_enabled(&self) -> Option<bool> {
        self.startup.get()
    }

    fn set_startup_enabled(&self, enabled: bool) -> bool {
        if !crate::startup::set_enabled(enabled) {
            return false;
        }
        self.startup.set(Some(enabled));
        true
    }

    fn open_url(&self, url: &str) {
        system::open_url(url);
    }

    fn pick_files(&self, filter: FileFilter, multiple: bool) -> LocalFuture<Result<Vec<Upload>, Failure>> {
        files::pick(system::active_window(), filter, multiple)
    }

    fn read_files(&self, paths: Vec<PathBuf>) -> LocalFuture<Result<Vec<Upload>, Failure>> {
        files::read_all(paths)
    }

    fn save_file(&self, file: Upload) -> LocalFuture<Result<(), Failure>> {
        files::save(system::active_window(), file)
    }

    fn play_sound(&self, sound: Sound) {
        self.audio.play_sound(sound);
    }

    fn stop_sound(&self, sound: Sound) {
        self.audio.stop_sound(sound);
    }

    fn set_output_device(&self, device: Option<&MediaDeviceId>) {
        self.audio.set_output_device(device.map(MediaDeviceId::as_str));
    }

    fn player(&self) -> Rc<dyn Player> {
        Rc::<DesktopPlayer>::clone(&self.player)
    }

    fn start_recording(
        &self,
        microphone: Option<&MediaDeviceId>,
        processing: salve_api::MicrophoneProcessing,
    ) -> LocalFuture<Result<Box<dyn Recorder>, Failure>> {
        let recorder =
            MicRecorder::start(microphone.map(MediaDeviceId::as_str), processing.noise_suppression)
                .map(|recorder| Box::new(recorder) as Box<dyn Recorder>);
        Box::pin(std::future::ready(recorder))
    }

    fn notify(&self, id: NotificationId, title: &str, body: &str) {
        self.notifier.show(id, title, body);
    }

    fn take_notification(&self) -> Option<NotificationId> {
        self.notifier.take_selection()
    }

    fn clear_notifications(&self) {
        self.notifier.clear();
    }

    fn utc_offset_minutes(&self, timestamp_ms: i64) -> i32 {
        jiff::Timestamp::from_millisecond(timestamp_ms)
            .map_or(0, |time| jiff::tz::TimeZone::system().to_offset(time).seconds() / 60)
    }

    fn now_ms(&self) -> i64 {
        SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as i64)
    }

    fn system_prefers_dark(&self) -> Option<bool> {
        system::prefers_dark()
    }

    fn windows_download_url(&self) -> Option<String> {
        None
    }

    fn updater(&self) -> Option<Rc<dyn Updater>> {
        self.updater.as_ref().map(Rc::clone)
    }
}
