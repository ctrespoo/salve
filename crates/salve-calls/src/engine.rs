use salve_api::{
    CallQuality, Failure, MediaDeviceId, MediaDevices, ShareAudio, SharePicker, ShareSourceId, ShareState,
    TrackId, VideoOutput,
};
use std::{rc::Rc, sync::Arc};

/// Nome, escolhido por quem usa o motor, para uma conexão com um SFU (por exemplo, a URL dele).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ConnectionId(pub Arc<str>);

/// Identidade do participante no SFU: a que vem no token e a que recebe as chaves E2EE.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ParticipantId(pub Arc<str>);

/// Dados para entrar em um SFU. Uma chamada tem uma conexão por SFU em uso.
#[derive(Clone)]
pub struct Connect {
    pub connection: ConnectionId,
    /// Endereço `ws://` ou `wss://`.
    pub url: String,
    pub token: String,
    /// `true` só no SFU em que este aparelho publica. Há no máximo um por vez.
    pub publish: bool,
    /// Cifra o que envia e decifra o que recebe com as chaves de [`CallEngine::set_key`].
    pub encrypted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrackSource {
    Microphone,
    Camera,
    Screen,
    ScreenAudio,
}

/// Tópico do aviso entre aparelhos do Salve: um byte, 1 para quem deixou de ouvir. Um segundo byte pede
/// a resposta de quem também deixou.
#[cfg(windows)]
pub(crate) const STATE_TOPIC: &str = "salve.state";

#[derive(Clone, Debug, PartialEq)]
pub enum EngineEvent {
    Connected(ConnectionId),
    Reconnecting(ConnectionId),
    Reconnected(ConnectionId),
    /// A conexão acabou. `failure` é `None` quando foi pedida.
    Disconnected {
        connection: ConnectionId,
        failure: Option<Failure>,
        /// O SFU derrubou esta conexão porque outra entrou com a mesma identidade.
        duplicate: bool,
    },
    /// Quem já estava no SFU é anunciado antes de [`EngineEvent::Connected`].
    ParticipantJoined {
        connection: ConnectionId,
        participant: ParticipantId,
    },
    ParticipantLeft {
        connection: ConnectionId,
        participant: ParticipantId,
    },
    /// Faixa remota anunciada. Microfone e câmera são recebidos sozinhos; tela e áudio da tela
    /// só depois de [`CallEngine::set_watching`]. Em conexão cifrada, uma faixa com
    /// `encrypted: false` nunca é recebida.
    TrackPublished {
        connection: ConnectionId,
        participant: ParticipantId,
        track: TrackId,
        source: TrackSource,
        muted: bool,
        encrypted: bool,
    },
    TrackUnpublished {
        connection: ConnectionId,
        participant: ParticipantId,
        track: TrackId,
        source: TrackSource,
    },
    TrackMuted {
        participant: ParticipantId,
        track: TrackId,
        source: TrackSource,
        muted: bool,
    },
    /// Todos os que estão falando agora, inclusive este aparelho.
    Speaking(Arc<[ParticipantId]>),
    Quality(CallQuality),
    /// Falta a chave para decifrar o que este participante envia.
    MissingKey(ParticipantId),
    /// A chave que faltava chegou.
    KeyRecovered(ParticipantId),
    /// Outro aparelho do Salve deixou de ouvir, ou voltou. Vai só pelo SFU.
    Deafened {
        participant: ParticipantId,
        deafened: bool,
    },
    /// Estado real do próprio microfone.
    Microphone(bool),
    /// A própria câmera: a faixa serve para mostrar a prévia.
    Camera(Option<TrackId>),
    /// Uma queda deixa [`ShareState::Interrupted`] sem encerrar a captura, que é publicada de novo
    /// quando a conexão volta. [`CallEngine::leave`] encerra.
    Share(ShareState),
    SharePicker(SharePicker),
    Devices(MediaDevices),
    /// Falha que não derruba a chamada (captura negada, janela fechada, aparelho sumiu).
    Problem(Failure),
}

/// Pedidos ao motor. Nenhum bloqueia; o resultado chega como [`EngineEvent`].
///
/// Na Web, [`CallEngine::start_share`], [`CallEngine::set_camera`] e
/// [`CallEngine::set_microphone`] precisam ser chamados dentro do gesto da pessoa.
pub trait CallEngine {
    fn connect(&self, connect: Connect);
    fn disconnect(&self, connection: &ConnectionId);
    /// Sai de todos os SFUs, para as capturas e esquece as chaves.
    fn leave(&self);

    /// Guarda a chave (32 bytes aleatórios) de um participante, própria ou alheia, sem mudar o
    /// índice usado no envio. Pode ser chamado antes de conectar.
    fn set_key(&self, participant: &ParticipantId, index: u8, key: &[u8]);
    /// Passa a cifrar o que este aparelho publica, agora e depois, com a chave deste índice.
    fn use_sender_key(&self, index: u8);

    fn set_microphone(&self, on: bool);
    fn set_camera(&self, on: bool);
    /// Silencia tudo que se ouve dos outros e avisa os demais pelo SFU. Não mexe no microfone.
    fn set_deafened(&self, deafened: bool);

    /// Responde com [`EngineEvent::SharePicker`] (mais de uma vez: a lista e depois miniaturas).
    fn refresh_share_sources(&self);
    /// `source` é `None` quando o navegador mostra o próprio seletor.
    fn start_share(&self, source: Option<&ShareSourceId>, audio: ShareAudio);
    fn stop_share(&self);

    /// Passa a receber (ou deixa de receber) a tela de quem publica esta faixa, com o áudio dela.
    fn set_watching(&self, track: &TrackId, watching: bool);
    /// 100 é o volume original.
    fn set_participant_volume(&self, participant: &ParticipantId, percent: u16);
    fn set_share_volume(&self, participant: &ParticipantId, percent: u16);

    /// Responde com [`EngineEvent::Devices`].
    fn refresh_devices(&self);
    /// `None` volta ao padrão do sistema. Vale agora e nas próximas chamadas.
    fn select_microphone(&self, device: Option<&MediaDeviceId>);
    fn select_speaker(&self, device: Option<&MediaDeviceId>);
    fn select_camera(&self, device: Option<&MediaDeviceId>);

    /// Vídeos das chamadas. Chame na thread da interface.
    fn video(&self) -> Rc<dyn VideoOutput>;
}
