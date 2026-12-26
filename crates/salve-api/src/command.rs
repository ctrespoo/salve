use crate::*;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    // Entrada. Responde `Outcome::Provider`.
    DiscoverProvider {
        server: Arc<str>,
    },
    SignInWithPassword {
        server: Arc<str>,
        user: Arc<str>,
        password: Secret,
    },
    /// Abre a página do provedor. `register` pede o cadastro em vez do login.
    SignInWithBrowser {
        server: Arc<str>,
        register: bool,
    },
    Register {
        server: Arc<str>,
        user: Arc<str>,
        password: Secret,
        token: Option<Arc<str>>,
    },
    CancelSignIn,
    SignOut,

    // Conta
    SetDisplayName(Arc<str>),
    SetAvatar(Option<Upload>),
    RenameDevice {
        device: DeviceId,
        name: Arc<str>,
    },

    // Segurança
    StartVerification {
        with: VerificationTarget,
    },
    AcceptVerification(VerificationId),
    ConfirmVerification {
        id: VerificationId,
        matches: bool,
    },
    CancelVerification(VerificationId),
    /// Responde `Outcome::RecoveryKey`. A chave aparece uma única vez.
    EnableRecovery,
    Recover {
        key: Secret,
    },

    // Pessoas e salas
    /// Responde `Outcome::People`.
    FindPeople {
        query: Arc<str>,
    },
    /// Abre a conversa existente ou cria outra. Responde `Outcome::Room`.
    StartDirect(UserId),
    CreateGroup {
        name: Arc<str>,
        avatar: Option<Upload>,
        invite: Vec<UserId>,
    },
    CreateCommunity {
        name: Arc<str>,
        avatar: Option<Upload>,
        with_default_channels: bool,
    },
    CreateCategory {
        community: RoomId,
        name: Arc<str>,
    },
    CreateChannel {
        community: RoomId,
        category: Option<RoomId>,
        name: Arc<str>,
        kind: ChannelKind,
        access: Access,
    },
    Join(RoomId),
    /// Aceita `#sala:servidor`, `!id:servidor` ou um link matrix.to.
    JoinByAddress(Arc<str>),
    Leave(RoomId),
    /// Responde `Outcome::Link`.
    MakeInviteLink(RoomId),
    Invite {
        room: RoomId,
        users: Vec<UserId>,
    },
    UpdateRoom {
        room: RoomId,
        name: Option<Arc<str>>,
        topic: Option<Arc<str>>,
        access: Option<Access>,
    },
    SetRoomAvatar {
        room: RoomId,
        image: Option<Upload>,
    },
    /// Não há como desfazer. A interface confirma antes.
    EnableEncryption(RoomId),
    SetHistoryAccess {
        room: RoomId,
        history: HistoryAccess,
    },
    SetNotifications {
        room: RoomId,
        mode: NotifyMode,
    },
    SetFavourite {
        room: RoomId,
        favourite: bool,
    },
    SetUnread {
        room: RoomId,
        unread: bool,
    },
    /// Denuncia a mensagem ou, sem `event`, a sala inteira aos responsáveis pelo servidor.
    Report {
        room: RoomId,
        event: Option<EventId>,
        reason: Arc<str>,
    },
    /// As mensagens de quem é ignorado somem. Atualiza `Event::Ignored`.
    SetIgnored {
        user: UserId,
        ignored: bool,
    },
    /// Responde `Outcome::Profile`.
    LoadProfile(UserId),
    /// Passa a receber `Event::Members` desta sala.
    WatchMembers(RoomId),
    UnwatchMembers(RoomId),
    SetRole {
        room: RoomId,
        user: UserId,
        role: Role,
    },
    Kick {
        room: RoomId,
        user: UserId,
        reason: Option<Arc<str>>,
    },
    Ban {
        room: RoomId,
        user: UserId,
        reason: Option<Arc<str>>,
    },
    Unban {
        room: RoomId,
        user: UserId,
    },

    // Mensagens
    /// Passa a receber `Event::Timeline` desta sala.
    OpenTimeline(RoomId),
    CloseTimeline(RoomId),
    LoadOlder(RoomId),
    /// Só tem efeito quando a linha do tempo está em um ponto antigo.
    LoadNewer(RoomId),
    /// Leva a linha do tempo aberta até a mensagem, com as que estão em volta dela.
    FocusMessage {
        room: RoomId,
        event: EventId,
    },
    /// Volta às mensagens mais recentes.
    FocusLatest(RoomId),
    /// Da mais nova para a mais antiga. `from` continua uma busca. Responde `Outcome::Messages`.
    SearchMessages {
        room: RoomId,
        query: Arc<str>,
        from: Option<Arc<str>>,
    },
    /// Responde `Outcome::Messages`.
    LoadPinned(RoomId),
    SetPinned {
        room: RoomId,
        event: EventId,
        pinned: bool,
    },
    /// Responde `Outcome::Link`.
    MakeMessageLink {
        room: RoomId,
        event: EventId,
    },
    Forward {
        from: RoomId,
        message: MessageId,
        to: Vec<RoomId>,
    },
    MarkRead(RoomId),
    SetTyping {
        room: RoomId,
        typing: bool,
    },
    // Os envios respondem quando a mensagem já apareceu em `Event::Timeline`, ainda a caminho do
    // servidor. O andamento segue em `Delivery`.
    SendText {
        room: RoomId,
        text: Arc<str>,
        mentions: Mentions,
        reply_to: Option<MessageId>,
    },
    SendFile {
        room: RoomId,
        file: Upload,
        caption: Option<Arc<str>>,
        reply_to: Option<MessageId>,
    },
    SendVoice {
        room: RoomId,
        recording: Recording,
        reply_to: Option<MessageId>,
    },
    // Editar, apagar, reagir e encaminhar respondem quando o provedor aceita. Se ele recusar, a
    // mudança é desfeita e o pedido falha. Sem rede, ficam esperando.
    EditMessage {
        room: RoomId,
        message: MessageId,
        text: Arc<str>,
        mentions: Mentions,
    },
    DeleteMessage {
        room: RoomId,
        message: MessageId,
        reason: Option<Arc<str>>,
    },
    ToggleReaction {
        room: RoomId,
        message: MessageId,
        key: Arc<str>,
    },
    RetrySend {
        room: RoomId,
        message: MessageId,
    },
    DiscardFailed {
        room: RoomId,
        message: MessageId,
    },
    /// Responde `Outcome::Media`.
    LoadMedia(MediaId),

    // Chamadas
    /// `ring` toca para os demais. Salas de voz entram sem tocar.
    JoinCall {
        room: RoomId,
        ring: bool,
        microphone: bool,
        camera: bool,
    },
    LeaveCall,
    DeclineCall(RoomId),
    SetMicrophone(bool),
    SetCamera(bool),
    /// Silencia tudo que se ouve na chamada.
    SetDeafened(bool),
    RefreshShareSources,
    /// `source` é `None` quando o seletor é do sistema. Só deve partir de um gesto explícito.
    StartShare {
        source: Option<ShareSourceId>,
        audio: ShareAudio,
    },
    StopShare,
    Watch(TrackId),
    StopWatching,
    SetParticipantVolume {
        user: UserId,
        percent: u16,
    },
    SetShareVolume {
        track: TrackId,
        percent: u16,
    },
    RefreshMediaDevices,
    SelectMicrophone(Option<MediaDeviceId>),
    SelectSpeaker(Option<MediaDeviceId>),
    SelectCamera(Option<MediaDeviceId>),
}

/// Quem o texto cita. No texto, cada pessoa aparece como `@nome`, e a sala inteira, como `@sala` ou
/// `@room`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mentions {
    pub people: Vec<Person>,
    pub everyone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerificationTarget {
    /// Outro aparelho desta conta.
    OwnDevices,
    User(UserId),
}

/// Texto que não aparece em logs.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(Arc<str>);

impl Secret {
    pub fn new(value: impl Into<Arc<str>>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(..)")
    }
}

#[derive(Clone, PartialEq)]
pub struct Upload {
    pub file_name: Arc<str>,
    pub mime: Arc<str>,
    pub bytes: Arc<[u8]>,
}

impl std::fmt::Debug for Upload {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Upload({}, {} bytes)", self.mime, self.bytes.len())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub audio: Upload,
    pub duration_ms: u64,
    /// Amplitudes de 0 a 255, no máximo 100.
    pub waveform: Arc<[u8]>,
}
