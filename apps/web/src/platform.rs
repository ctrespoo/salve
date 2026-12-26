//! A [`Platform`] do navegador.

use crate::{js, webm};
use salve_api::{
    Failure, FailureKind, FileFilter, LocalFuture, MediaDeviceId, Platform, PlatformKind, Player,
    PlayerStatus, Recorder, Recording, Sound, Updater, Upload,
};
use std::{future::ready, path::PathBuf, rc::Rc, sync::Arc};
use wasm_bindgen::{JsCast as _, JsValue};
use wasm_bindgen_futures::JsFuture;

/// Caminho servido pelo site, que redireciona para o instalador atual.
const WINDOWS_DOWNLOAD: &str = "/download/windows";

/// Os arquivos escolhidos vão inteiros para a memória, limitada no WebAssembly.
const MAX_PICK_BYTES: u64 = 200 * 1024 * 1024;

fn pick_failure(error: JsValue) -> Failure {
    let kind = match describe(&error).0.as_str() {
        "FileTooLarge" => FailureKind::FileTooLarge { limit_bytes: Some(MAX_PICK_BYTES) },
        _ => FailureKind::Storage,
    };
    failure(kind, &error)
}

macro_rules! sounds {
    ($($sound:ident => $file:literal),* $(,)?) => {
        [$((Sound::$sound, include_bytes!(concat!("../../../design/sons/", $file, ".wav")).as_slice())),*]
    };
}

const SOUNDS: [(Sound, &[u8]); 12] = sounds![
    Message => "mensagem",
    IncomingCall => "chamada-recebida",
    Calling => "chamando",
    JoinRoom => "entrar-na-sala",
    LeaveRoom => "sair-da-sala",
    MicrophoneOn => "microfone-ligado",
    MicrophoneOff => "microfone-desligado",
    ShareStarted => "transmissao-iniciada",
    ShareEnded => "transmissao-encerrada",
    Deafened => "ouvir-desligado",
    Undeafened => "ouvir-ligado",
    Disconnected => "conexao-caiu",
];

fn index(sound: Sound) -> Option<u32> {
    SOUNDS.iter().position(|(known, _)| *known == sound).and_then(|index| u32::try_from(index).ok())
}

/// `Error.name` e a mensagem de uma exceção.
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

/// Registra uma falha de algo que o contrato não devolve.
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

/// Áudio gravado, já no contêiner que os outros clientes entendem.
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
            file_name: format!("mensagem-de-voz.{extension}").into(),
            mime: mime.into(),
            bytes: bytes.into(),
        },
        duration_ms,
        waveform: waveform.into(),
    }
}

/// Espera o navegador entregar o áudio gravado.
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
        report("nível do microfone", js::recording_level(&self.session)).map_or(0.0, |level| level as f32)
    }

    fn elapsed_ms(&self) -> u64 {
        report("duração da gravação", js::recording_elapsed_ms(&self.session)).map_or(0, |ms| ms as u64)
    }

    fn paused(&self) -> bool {
        report("estado da gravação", js::recording_paused(&self.session)).unwrap_or(false)
    }

    fn pause(&self) {
        report("pausar gravação", js::pause_recording(&self.session));
    }

    fn resume(&self) {
        report("continuar gravação", js::resume_recording(&self.session));
    }

    fn preview(&self) -> LocalFuture<Result<Recording, Failure>> {
        recorded(js::preview_recording(&self.session))
    }

    fn finish(self: Box<Self>) -> LocalFuture<Result<Recording, Failure>> {
        recorded(js::finish_recording(&self.session))
    }

    fn cancel(self: Box<Self>) {
        report("cancelar gravação", js::cancel_recording(&self.session));
    }
}

struct BrowserPlayer;

impl Player for BrowserPlayer {
    fn play_audio(&self, id: &str, mime: &str, bytes: Arc<[u8]>, from_ms: u64) {
        report("tocar áudio", js::play_audio(id, mime, &bytes, from_ms as f64));
    }

    fn open_video(&self, _id: &str, mime: &str, bytes: Arc<[u8]>) {
        self.pause();
        let english = report("idioma", js::read_setting("language")).flatten().as_deref() == Some("en");
        report("abrir vídeo", js::open_video(mime, &bytes, if english { "Close" } else { "Fechar" }));
    }

    fn pause(&self) {
        report("pausar áudio", js::pause_audio());
    }

    fn set_speed(&self, speed: f32) {
        report("velocidade do áudio", js::set_speed(speed.clamp(0.5, 3.0)));
    }

    fn status(&self) -> Option<PlayerStatus> {
        let status = report("estado do áudio", js::audio_status())??;
        Some(PlayerStatus {
            id: status.get(0).as_string()?.into(),
            playing: status.get(1).as_bool()?,
            position_ms: status.get(2).as_f64()? as u64,
        })
    }
}

pub struct Web {
    player: Rc<BrowserPlayer>,
}

impl Web {
    pub fn new() -> Self {
        for (id, (_, bytes)) in (0u32..).zip(SOUNDS) {
            report("carregar som", js::load_sound(id, bytes));
        }
        Self { player: Rc::new(BrowserPlayer) }
    }
}

impl Platform for Web {
    fn kind(&self) -> PlatformKind {
        PlatformKind::Web
    }

    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }

    fn read_setting(&self, key: &str) -> Option<String> {
        report("ler preferência", js::read_setting(key)).flatten()
    }

    fn write_setting(&self, key: &str, value: &str) {
        report("gravar preferência", js::write_setting(key, value));
    }

    fn open_url(&self, url: &str) {
        report("abrir endereço", js::open_url(url));
    }

    fn pick_files(&self, filter: FileFilter, multiple: bool) -> LocalFuture<Result<Vec<Upload>, Failure>> {
        let accept = match filter {
            FileFilter::Any => "",
            FileFilter::Images => "image/*",
            FileFilter::ImagesAndVideos => "image/*,video/*",
        };
        let picking = js::pick_files(accept, multiple, MAX_PICK_BYTES as f64);
        Box::pin(async move {
            let files = JsFuture::from(picking.map_err(unexpected)?).await.map_err(pick_failure)?;
            Ok(files.unchecked_into::<js_sys::Array>().iter().map(|entry| upload(&entry)).collect())
        })
    }

    fn read_files(&self, _paths: Vec<PathBuf>) -> LocalFuture<Result<Vec<Upload>, Failure>> {
        let failure = Failure::new(FailureKind::Storage, "o navegador não lê arquivos pelo caminho");
        Box::pin(ready(Err(failure)))
    }

    fn save_file(&self, file: Upload) -> LocalFuture<Result<(), Failure>> {
        let saved = js::save_file(&file.file_name, &file.bytes);
        Box::pin(ready(saved.map_err(|error| failure(FailureKind::Storage, &error))))
    }

    fn play_sound(&self, sound: Sound) {
        let repeat = matches!(sound, Sound::IncomingCall | Sound::Calling);
        if let Some(id) = index(sound) {
            report("tocar som", js::play_sound(id, repeat));
        }
    }

    fn stop_sound(&self, sound: Sound) {
        if let Some(id) = index(sound) {
            report("parar som", js::stop_sound(id));
        }
    }

    fn set_output_device(&self, device: Option<&MediaDeviceId>) {
        let id = device.map_or("", MediaDeviceId::as_str);
        report("saída de áudio", js::set_output_device(id));
    }

    fn player(&self) -> Rc<dyn Player> {
        Rc::<BrowserPlayer>::clone(&self.player)
    }

    fn start_recording(&self) -> LocalFuture<Result<Box<dyn Recorder>, Failure>> {
        let starting = js::start_recording();
        Box::pin(async move {
            let session =
                JsFuture::from(starting.map_err(microphone_failure)?).await.map_err(microphone_failure)?;
            Ok(Box::new(BrowserRecorder { session }) as Box<dyn Recorder>)
        })
    }

    fn notify(&self, title: &str, body: &str) {
        report("aviso", js::notify(title, body));
    }

    fn utc_offset_minutes(&self, timestamp_ms: i64) -> i32 {
        report("fuso horário", js::utc_offset_minutes(timestamp_ms as f64))
            .map_or(0, |minutes| minutes as i32)
    }

    fn now_ms(&self) -> i64 {
        report("relógio", js::now_ms()).map_or(0, |ms| ms as i64)
    }

    fn system_prefers_dark(&self) -> Option<bool> {
        report("tema do sistema", js::prefers_dark())
    }

    fn windows_download_url(&self) -> Option<String> {
        Some(WINDOWS_DOWNLOAD.to_owned())
    }

    fn updater(&self) -> Option<Rc<dyn Updater>> {
        None
    }
}
