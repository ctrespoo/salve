use crate::{Failure, MediaDeviceId, Recording, Upload};
use std::{future::Future, path::PathBuf, pin::Pin, rc::Rc, sync::Arc};

/// Futuro que roda na thread da interface.
pub type LocalFuture<T> = Pin<Box<dyn Future<Output = T>>>;

/// O que muda entre Windows, Web e, depois, Android e iOS.
pub trait Platform {
    fn kind(&self) -> PlatformKind;

    /// Versão mostrada em "Sobre o Salve".
    fn version(&self) -> &str;

    /// Preferências deste aparelho. Disponíveis antes do login.
    fn read_setting(&self, key: &str) -> Option<String>;
    fn write_setting(&self, key: &str, value: &str);

    fn open_url(&self, url: &str);

    /// Lista vazia quando a pessoa cancela. Chame dentro do gesto que abriu o seletor.
    fn pick_files(&self, filter: FileFilter, multiple: bool) -> LocalFuture<Result<Vec<Upload>, Failure>>;
    /// Arquivos soltos na janela ou colados como caminhos. Só no Windows.
    fn read_files(&self, paths: Vec<PathBuf>) -> LocalFuture<Result<Vec<Upload>, Failure>>;
    fn save_file(&self, file: Upload) -> LocalFuture<Result<(), Failure>>;

    /// Toca um som do aplicativo. Um som repetido para com [`Platform::stop_sound`].
    fn play_sound(&self, sound: Sound);
    fn stop_sound(&self, sound: Sound);
    /// Saída usada pelos sons e pelo reprodutor. `None` segue o padrão do sistema.
    fn set_output_device(&self, device: Option<&MediaDeviceId>);

    /// Reproduz mídia recebida (voz, vídeo). Um por vez.
    fn player(&self) -> Rc<dyn Player>;
    fn start_recording(&self) -> LocalFuture<Result<Box<dyn Recorder>, Failure>>;

    /// Aviso do sistema. Clicar nele traz a janela à frente.
    fn notify(&self, title: &str, body: &str);

    /// Diferença do horário local para UTC naquele instante.
    fn utc_offset_minutes(&self, timestamp_ms: i64) -> i32;
    fn now_ms(&self) -> i64;
    fn system_prefers_dark(&self) -> Option<bool>;

    /// Endereço do instalador do Windows. `None` no aplicativo instalado.
    fn windows_download_url(&self) -> Option<String>;

    /// `None` onde a loja ou o servidor cuidam da atualização.
    fn updater(&self) -> Option<Rc<dyn Updater>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformKind {
    Windows,
    Web,
    Android,
    Ios,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileFilter {
    Any,
    Images,
    ImagesAndVideos,
}

/// Os arquivos estão em `design/sons`.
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
    /// Deixou de ouvir a chamada.
    Deafened,
    Undeafened,
    /// A conexão da chamada caiu.
    Disconnected,
}

pub trait Recorder {
    /// Amplitude atual, de 0 a 1.
    fn level(&self) -> f32;
    /// Sem contar as pausas.
    fn elapsed_ms(&self) -> u64;
    fn paused(&self) -> bool;
    fn pause(&self);
    /// Continua a mesma gravação.
    fn resume(&self);
    /// O que foi gravado até agora, para ouvir antes de enviar. Chame em pausa.
    fn preview(&self) -> LocalFuture<Result<Recording, Failure>>;
    fn finish(self: Box<Self>) -> LocalFuture<Result<Recording, Failure>>;
    fn cancel(self: Box<Self>);
}

pub trait Player {
    /// Substitui o que estiver tocando.
    fn play_audio(&self, id: &str, mime: &str, bytes: Arc<[u8]>, from_ms: u64);
    /// Mostra o vídeo em um reprodutor da plataforma.
    fn open_video(&self, id: &str, mime: &str, bytes: Arc<[u8]>);
    fn pause(&self);
    /// 1.0 é a velocidade original. Vale para o que toca agora e depois, sem mudar o tom.
    fn set_speed(&self, speed: f32);
    fn status(&self) -> Option<PlayerStatus>;
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlayerStatus {
    pub id: Arc<str>,
    pub playing: bool,
    pub position_ms: u64,
}

/// Atualização automática do aplicativo instalado.
pub trait Updater {
    fn state(&self) -> UpdateState;
    fn check(&self);
    /// Fecha, atualiza e reabre. Só tem efeito em [`UpdateState::Ready`].
    fn restart_and_apply(&self);
}

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateState {
    /// Compilação de desenvolvimento ou cópia não instalada.
    Disabled,
    UpToDate,
    Checking,
    Downloading {
        version: Arc<str>,
        percent: u8,
    },
    /// Baixada e conferida. Será aplicada ao reiniciar.
    Ready {
        version: Arc<str>,
        notes: Option<Arc<str>>,
    },
    Failed(Failure),
}
