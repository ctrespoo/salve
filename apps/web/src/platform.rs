//! Browser implementation of [`Platform`].

use crate::{js, webm};
use salve_api::{
    AttachmentBudget, Failure, FailureKind, FileFilter, Install, LocalFuture, MediaDeviceId, NotificationId,
    NotificationPermission, OfflineCopy, Platform, PlatformKind, Player, PlayerState, PlayerStatus, Recorder,
    Recording, Sound, Updater, Upload, WebApp,
};
use std::{cell::Cell, future::ready, path::PathBuf, rc::Rc, sync::Arc};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;

/// GitHub redirects this stable download URL to the latest Windows installer.
const WINDOWS_DOWNLOAD: &str =
    "https://github.com/ctrespoo/salve/releases/latest/download/Salve-win-Setup.exe";

fn pick_failure(error: JsValue) -> Failure {
    let kind = match describe(&error).0.as_str() {
        "AttachmentLimit" => AttachmentBudget::new(PlatformKind::Web).exceeded(),
        _ => FailureKind::Storage,
    };
    failure(kind, &error)
}

fn index(sound: Sound) -> Option<u32> {
    salve_ui::SOUNDS.iter().position(|&known| known == sound).and_then(|i| u32::try_from(i).ok())
}

/// Get the exception's `Error.name` and message.
fn describe(error: &JsValue) -> (String, String) {
    let field = |name: &str| {
        js_sys::Reflect::get(error, &JsValue::from_str(name)).ok().and_then(|value| value.as_string())
    };
    let name = field("name").unwrap_or_default();
    let message = field("message").unwrap_or_else(|| format!("{error:?}"));
    (name, message)
}

fn failure(kind: FailureKind, error: &JsValue) -> Failure {
    let (name, message) = describe(error);
    Failure::new(kind, format!("{name}: {message}"))
}

fn unexpected(error: JsValue) -> Failure {
    failure(FailureKind::Unexpected, &error)
}

fn microphone_failure(error: JsValue) -> Failure {
    let kind = match describe(&error).0.as_str() {
        "NotAllowedError" | "SecurityError" => FailureKind::MicrophoneDenied,
        _ => FailureKind::DeviceNotFound,
    };
    failure(kind, &error)
}

/// Log failures for operations whose public API does not return an error.
fn report<T>(what: &str, result: Result<T, JsValue>) -> Option<T> {
    result.map_err(|error| log::warn!("{what}: {}", describe(&error).1)).ok()
}

fn upload(entry: &JsValue) -> Upload {
    let entry: &js_sys::Array = entry.unchecked_ref();
    let mime = entry.get(1).as_string().unwrap_or_default();
    Upload {
        file_name: entry.get(0).as_string().unwrap_or_default().into(),
        mime: if mime.is_empty() { "application/octet-stream".into() } else { mime.into() },
        bytes: js_sys::Uint8Array::new(&entry.get(2)).to_vec().into(),
    }
}

/// Recorded audio in a container supported by other clients.
fn recording(mime: &str, bytes: Vec<u8>, duration_ms: u64, waveform: Vec<u8>) -> Recording {
    let container = mime.split(';').next().unwrap_or_default();
    let (mime, extension, bytes) = match container {
        "audio/webm" => match webm::opus_to_ogg(&bytes) {
            Some(ogg) => ("audio/ogg", "ogg", ogg),
            None => ("audio/webm", "webm", bytes),
        },
        "audio/mp4" => ("audio/mp4", "m4a", bytes),
        _ => ("audio/ogg", "ogg", bytes),
    };
    Recording {
        audio: Upload {
            file_name: format!("voice.{extension}").into(),
            mime: mime.into(),
            bytes: bytes.into(),
        },
        duration_ms,
        waveform: waveform.into(),
    }
}

/// Wait for the browser to deliver the recording.
fn recorded(promise: Result<js_sys::Promise, JsValue>) -> LocalFuture<Result<Recording, Failure>> {
    Box::pin(async move {
        let parts = JsFuture::from(promise.map_err(unexpected)?).await.map_err(unexpected)?;
        let parts: js_sys::Array = parts.unchecked_into();
        Ok(recording(
            &parts.get(0).as_string().unwrap_or_default(),
            js_sys::Uint8Array::new(&parts.get(1)).to_vec(),
            parts.get(2).as_f64().unwrap_or(0.0) as u64,
            js_sys::Uint8Array::new(&parts.get(3)).to_vec(),
        ))
    })
}

struct BrowserRecorder {
    session: JsValue,
}

impl Recorder for BrowserRecorder {
    fn level(&self) -> f32 {
        report("microphone level", js::recording_level(&self.session)).map_or(0.0, |level| level as f32)
    }

    fn elapsed_ms(&self) -> u64 {
        report("recording duration", js::recording_elapsed_ms(&self.session)).map_or(0, |ms| ms as u64)
    }

    fn paused(&self) -> bool {
        report("recording state", js::recording_paused(&self.session)).unwrap_or(false)
    }

    fn pause(&self) {
        report("pause recording", js::pause_recording(&self.session));
    }

    fn resume(&self) {
        report("resume recording", js::resume_recording(&self.session));
    }

    fn preview(&self) -> LocalFuture<Result<Recording, Failure>> {
        recorded(js::preview_recording(&self.session))
    }

    fn finish(self: Box<Self>) -> LocalFuture<Result<Recording, Failure>> {
        recorded(js::finish_recording(&self.session))
    }

    fn cancel(self: Box<Self>) {
        report("cancel recording", js::cancel_recording(&self.session));
    }
}

struct BrowserPlayer;

impl Player for BrowserPlayer {
    fn play_audio(&self, id: &str, mime: &str, bytes: Arc<[u8]>, from_ms: u64) {
        report("play audio", js::play_audio(id, mime, &bytes, from_ms as f64));
    }

    fn open_video(&self, _id: &str, mime: &str, bytes: Arc<[u8]>) {
        self.pause();
        let language = report("language", js::read_setting("language")).flatten();
        let labels = salve_i18n::Language::from_setting(language.as_deref()).texts();
        report("open video", js::open_video(mime, &bytes, labels.close));
    }

    fn pause(&self) {
        report("pause audio", js::pause_audio());
    }

    fn resume(&self) {
        report("resume audio", js::resume_audio());
    }

    fn stop(&self) {
        report("stop playback", js::stop_playback());
    }

    fn set_speed(&self, speed: f32) {
        report("playback speed", js::set_speed(speed.clamp(0.5, 3.0)));
    }

    fn status(&self) -> Option<PlayerStatus> {
        let status = report("audio state", js::audio_status())??;
        Some(PlayerStatus {
            id: status.get(0).as_string()?.into(),
            state: match status.get(1).as_string()?.as_str() {
                "playing" => PlayerState::Playing,
                "paused" => PlayerState::Paused,
                "ended" => PlayerState::Ended,
                _ => PlayerState::Failed,
            },
            position_ms: status.get(2).as_f64()? as u64,
        })
    }
}

pub struct Web {
    link_sharing: bool,
    back_steps: Cell<Option<u8>>,
    player: Rc<BrowserPlayer>,
}

impl Web {
    pub fn new() -> Self {
        for (id, &sound) in (0u32..).zip(salve_ui::SOUNDS) {
            report("load sound", js::load_sound(id, salve_ui::sound_bytes(sound)));
        }
        Self {
            link_sharing: js::can_share_link().unwrap_or(false),
            back_steps: Cell::default(),
            player: Rc::new(BrowserPlayer),
        }
    }
}

impl Platform for Web {
    fn external_login_only(&self) -> bool {
        cfg!(feature = "pages")
    }

    fn kind(&self) -> PlatformKind {
        PlatformKind::Web
    }

    fn web_client_url(&self) -> Option<String> {
        js::web_client_url().ok()
    }

    fn can_share_link(&self) -> bool {
        self.link_sharing
    }

    fn try_share_link(&self, link: &str) -> LocalFuture<bool> {
        let Ok(request) = js::try_share_link(link) else { return Box::pin(ready(false)) };
        Box::pin(async move { JsFuture::from(request).await.is_ok_and(|value| value.is_truthy()) })
    }

    fn take_launch_link(&self) -> Option<String> {
        js::take_launch_link().ok().flatten()
    }

    fn supports_location(&self) -> bool {
        true
    }

    fn locate_once(&self) -> LocalFuture<Option<salve_api::GeoPoint>> {
        let request = js::locate_once();
        Box::pin(async move {
            let value = JsFuture::from(request.ok()?).await.ok()?.as_string()?;
            salve_api::GeoPoint::geo_uri(&value)
        })
    }

    fn set_back_steps(&self, depth: u8) {
        if self.back_steps.replace(Some(depth)) != Some(depth) {
            report("browser history", js::set_back_steps(depth));
        }
    }

    fn take_back_request(&self) -> bool {
        let requested = js::take_back_request().unwrap_or(false);
        if requested {
            // A dirty form can ask for confirmation and stay at the same depth.
            self.back_steps.set(None);
        }
        requested
    }

    fn web_app(&self) -> Option<WebApp> {
        let install = match js::install_state() {
            Ok(2) => Install::Installed,
            Ok(1) => Install::Prompt,
            _ => Install::BrowserMenu,
        };
        let offline = match js::offline_state() {
            Ok(1) => OfflineCopy::Off,
            Ok(2) => OfflineCopy::Preparing,
            Ok(3) => OfflineCopy::Ready,
            Ok(4) => OfflineCopy::UpdateReady,
            Ok(5) => OfflineCopy::Failed,
            _ => OfflineCopy::Unavailable,
        };
        Some(WebApp { install, offline })
    }

    fn install_app(&self) {
        report("install app", js::install_app());
    }

    fn set_offline_copy(&self, enabled: bool) {
        report("manage client files", js::set_offline(enabled));
    }

    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn read_setting(&self, key: &str) -> Option<String> {
        report("read preference", js::read_setting(key)).flatten()
    }

    fn write_setting(&self, key: &str, value: &str) -> bool {
        report("saving preference", js::write_setting(key, value)).is_some()
    }

    fn open_url(&self, url: &str) {
        report("open URL", js::open_url(url));
    }

    fn pick_files(&self, filter: FileFilter, multiple: bool) -> LocalFuture<Result<Vec<Upload>, Failure>> {
        let accept = match filter {
            FileFilter::Any => "",
            FileFilter::Images | FileFilter::Camera => "image/*",
            FileFilter::ImagesAndVideos => "image/*,video/*",
            FileFilter::Badge => "image/png,image/jpeg",
            FileFilter::Profile(salve_api::ProfileSlot::AvatarGif) => "image/gif",
            FileFilter::Profile(salve_api::ProfileSlot::Banner) => "image/png,image/jpeg,image/gif",
        };
        let image_limit = filter.image_limit();
        let picking = js::pick_files(
            accept,
            multiple,
            filter == FileFilter::Camera,
            AttachmentBudget::MAX_FILES as u32,
            if let Some(bytes) = image_limit {
                bytes as f64
            } else {
                AttachmentBudget::new(PlatformKind::Web).remaining() as f64
            },
        );
        Box::pin(async move {
            let files = JsFuture::from(picking.map_err(unexpected)?).await.map_err(|e| {
                let mut failure = pick_failure(e);
                if image_limit.is_some() && matches!(failure.kind, FailureKind::AttachmentLimit { .. }) {
                    failure.kind = FailureKind::InvalidProfileImage;
                }
                failure
            })?;
            Ok(files.unchecked_into::<js_sys::Array>().iter().map(|entry| upload(&entry)).collect())
        })
    }

    fn read_files(&self, _paths: Vec<PathBuf>) -> LocalFuture<Result<Vec<Upload>, Failure>> {
        let failure = Failure::new(FailureKind::Storage, "the browser cannot read a file by path");
        Box::pin(ready(Err(failure)))
    }

    fn save_file(&self, file: Upload) -> LocalFuture<Result<(), Failure>> {
        let saved = js::save_file(&file.file_name, &file.bytes);
        Box::pin(ready(saved.map_err(|error| failure(FailureKind::Storage, &error))))
    }

    fn play_sound(&self, sound: Sound) {
        let repeat = sound.repeats();
        if let Some(id) = index(sound) {
            report("play sound", js::play_sound(id, repeat));
        }
    }

    fn stop_sound(&self, sound: Sound) {
        if let Some(id) = index(sound) {
            report("stop sound", js::stop_sound(id));
        }
    }

    fn set_output_device(&self, device: Option<&MediaDeviceId>) {
        let id = device.map_or("", MediaDeviceId::as_str);
        report("audio output", js::set_output_device(id));
    }

    fn player(&self) -> Rc<dyn Player> {
        Rc::<BrowserPlayer>::clone(&self.player)
    }

    fn start_recording(
        &self,
        microphone: Option<&MediaDeviceId>,
        processing: salve_api::MicrophoneProcessing,
    ) -> LocalFuture<Result<Box<dyn Recorder>, Failure>> {
        let starting = js::start_recording(
            processing.echo_cancellation,
            processing.noise_suppression,
            microphone.map_or("", MediaDeviceId::as_str),
        );
        Box::pin(async move {
            let session =
                JsFuture::from(starting.map_err(microphone_failure)?).await.map_err(microphone_failure)?;
            Ok(Box::new(BrowserRecorder { session }) as Box<dyn Recorder>)
        })
    }

    fn cancel_recording_request(&self) {
        report("cancel microphone request", js::cancel_recording_request());
    }

    fn notification_permission(&self) -> NotificationPermission {
        match js::notification_permission().as_deref() {
            Ok("granted") => NotificationPermission::Granted,
            Ok("default") => NotificationPermission::Prompt,
            Ok("denied") => NotificationPermission::Denied,
            _ => NotificationPermission::Unavailable,
        }
    }

    fn request_notifications(&self) {
        report("request notifications", js::request_notifications());
    }

    fn set_app_badge(&self, badge: salve_api::AppBadge) {
        report("app badge", js::set_app_badge(badge.count()));
    }

    fn notify(&self, id: NotificationId, title: &str, body: &str) {
        report("notification", js::notify(id.get(), title, body));
    }

    fn take_notification(&self) -> Option<NotificationId> {
        NotificationId::new(js::take_notification().ok()?)
    }

    fn clear_notifications(&self) {
        report("clear notifications", js::clear_notifications());
    }

    fn utc_offset_minutes(&self, timestamp_ms: i64) -> i32 {
        // JavaScript reports the offset west of UTC, so flip its sign.
        -js_sys::Date::new(&JsValue::from_f64(timestamp_ms as f64)).get_timezone_offset() as i32
    }

    fn now_ms(&self) -> i64 {
        js_sys::Date::now() as i64
    }

    fn system_prefers_dark(&self) -> Option<bool> {
        report("system theme", js::prefers_dark())
    }

    fn windows_download_url(&self) -> Option<String> {
        Some(WINDOWS_DOWNLOAD.to_owned())
    }

    fn updater(&self) -> Option<Rc<dyn Updater>> {
        None
    }
}
