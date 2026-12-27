use crate::{Failure, MediaDeviceId, Person, RoomId, ShareSourceId, TrackId};
use std::sync::Arc;

/// Chamada da qual este aparelho participa. Há no máximo uma.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub room: RoomId,
    pub phase: CallPhase,
    pub connected_at_ms: Option<i64>,
    /// Este aparelho é o primeiro da lista.
    pub participants: Arc<[Participant]>,
    pub quality: CallQuality,
    pub encrypted: bool,
    /// O que a pessoa escolheu. Vale também enquanto a chamada conecta.
    pub microphone: bool,
    pub deafened: bool,
    pub share: ShareState,
    /// Transmissão que esta pessoa escolheu assistir.
    pub watching: Option<TrackId>,
    /// Quem falha ao capturar continua na chamada. A interface mostra o motivo.
    pub problem: Option<Failure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallPhase {
    /// Chamando alguém que ainda não atendeu.
    Ringing,
    Connecting,
    Connected,
    Reconnecting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallQuality {
    Unknown,
    Good,
    Fair,
    Poor,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Participant {
    pub person: Person,
    /// A mesma pessoa pode entrar com mais de um aparelho.
    pub device: crate::DeviceId,
    pub me: bool,
    pub speaking: bool,
    /// `None` enquanto não se sabe, como quando este aparelho ainda conecta.
    pub microphone: Option<bool>,
    pub camera: Option<TrackId>,
    pub share: Option<RemoteShare>,
    /// Não está ouvindo a chamada. Só se sabe de quem usa o Salve.
    pub deafened: bool,
    /// `false` enquanto entra e depois que a conexão dela cai.
    pub connected: bool,
    /// Falta a chave para decifrar o que esta pessoa envia.
    pub undecryptable: bool,
    /// 100 é o volume original, até 200. Só vale neste aparelho. Outro aparelho desta conta começa em 0,
    /// para não haver eco.
    pub volume_percent: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RemoteShare {
    pub track: TrackId,
    pub has_audio: bool,
    pub volume_percent: u16,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShareState {
    Off,
    Starting,
    /// A conexão caiu e ninguém vê a transmissão. Ela volta junto com a conexão.
    Interrupted,
    On {
        title: Option<Arc<str>>,
        preview: Option<TrackId>,
        audio: ShareAudio,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareAudio {
    None,
    /// Só o programa transmitido.
    Application,
    /// Todo o som do computador, menos o do próprio Salve.
    System,
}

/// Como este aparelho escolhe o que transmitir.
#[derive(Clone, Debug, PartialEq)]
pub enum SharePicker {
    Loading,
    /// O Salve mostra as opções.
    Sources(Arc<[ShareSource]>),
    /// O navegador ou o sistema mostra o próprio seletor depois de confirmar.
    System {
        audio_may_be_available: bool,
    },
    Unavailable(Failure),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ShareSource {
    pub id: ShareSourceId,
    pub kind: ShareSourceKind,
    pub title: Arc<str>,
    pub thumbnail: Option<Frame>,
    /// Áudios possíveis para esta fonte, do mais indicado ao menos indicado.
    pub audio: Arc<[ShareAudio]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShareSourceKind {
    Screen,
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotAnswered {
    Declined,
    TimedOut,
}

#[derive(Clone, Debug, PartialEq)]
pub struct IncomingCall {
    pub room: RoomId,
    pub from: Person,
    pub video: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MediaDevices {
    pub microphones: Arc<[MediaDevice]>,
    pub speakers: Arc<[MediaDevice]>,
    pub cameras: Arc<[MediaDevice]>,
    pub microphone: Option<MediaDeviceId>,
    pub speaker: Option<MediaDeviceId>,
    pub camera: Option<MediaDeviceId>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediaDevice {
    pub id: MediaDeviceId,
    pub name: Arc<str>,
}

/// Quadro BGRA, sem espaço entre linhas. Clonar compartilha os pixels.
#[derive(Clone, PartialEq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<[u8]>,
    /// Cresce a cada quadro. Permite saber se há algo novo a desenhar.
    pub sequence: u64,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({}x{} #{})", self.width, self.height, self.sequence)
    }
}

/// Área em pixels lógicos da janela.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Vídeos das chamadas, fora do fluxo de eventos para não copiar quadros.
pub trait VideoOutput {
    fn method(&self) -> VideoMethod;

    /// Quadro mais recente. Só em [`VideoMethod::Frames`].
    fn latest_frame(&self, track: &TrackId) -> Option<Frame>;

    /// Largura e altura originais, quando conhecidas.
    fn size(&self, track: &TrackId) -> Option<(u32, u32)>;

    /// Posiciona o vídeo sobre a interface. Só em [`VideoMethod::Overlay`]. `None` esconde.
    ///
    /// O vídeo fica acima de tudo que o GPUI desenha. `covers` são os menus e diálogos abertos: ali o
    /// vídeo não aparece. `clip` limita a área visível e `corner_radius` arredonda os cantos.
    fn place(&self, track: &TrackId, area: Option<Rect>, clip: Rect, corner_radius: f32, covers: &[Rect]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoMethod {
    /// A interface desenha os quadros.
    Frames,
    /// A plataforma desenha o vídeo na área informada.
    Overlay,
}
