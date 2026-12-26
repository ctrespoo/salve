//! A [`Platform`] do Windows.

use crate::{
    audio::Audio, files, media::VideoCache, notify::Notifier, recorder::MicRecorder, settings::Settings,
    system,
};
use futures_channel::mpsc::UnboundedSender;
use salve_api::{
    Failure, FileFilter, LocalFuture, MediaDeviceId, Platform, PlatformKind, Player, PlayerStatus, Recorder,
    Sound, Updater, Upload,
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

    fn status(&self) -> Option<PlayerStatus> {
        self.audio.voice_status()
    }

    fn set_speed(&self, speed: f32) {
        self.audio.set_speed(speed);
    }
}

pub struct Desktop {
    settings: Settings,
    audio: Rc<Audio>,
    player: Rc<DesktopPlayer>,
    notifier: Notifier,
    updater: Option<Rc<dyn Updater>>,
}

impl Desktop {
    /// `home` guarda as preferências; `cache`, o que pode ser apagado a cada abertura.
    pub fn new(
        home: &Path,
        cache: &Path,
        activate: UnboundedSender<()>,
        updater: Option<Rc<dyn Updater>>,
    ) -> Self {
        let audio = Rc::new(Audio::new());
        Self {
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

    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn read_setting(&self, key: &str) -> Option<String> {
        self.settings.get(key)
    }

    fn write_setting(&self, key: &str, value: &str) {
        self.settings.set(key, value);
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

    fn start_recording(&self) -> LocalFuture<Result<Box<dyn Recorder>, Failure>> {
        let recorder = MicRecorder::start().map(|recorder| Box::new(recorder) as Box<dyn Recorder>);
        Box::pin(std::future::ready(recorder))
    }

    fn notify(&self, title: &str, body: &str) {
        self.notifier.show(title, body);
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
