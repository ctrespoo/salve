use crate::{EventId, Failure, MediaId, MessageId, Person, PreviewContent, RoomId};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub room: RoomId,
    /// Do mais antigo para o mais novo.
    pub items: Arc<[TimelineItem]>,
    pub history: History,
    /// Mensagem que levou a linha do tempo a um ponto antigo. `None` nas mais recentes.
    pub focus: Option<EventId>,
    /// Mensagens mais novas que as de `items`. Nas mais recentes, sempre `Complete`.
    pub newer: History,
    pub typing: Arc<[Person]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum History {
    Idle,
    Loading,
    /// Não há mais nada nesta direção.
    Complete,
    Failed(Failure),
}

#[derive(Clone, Debug, PartialEq)]
pub enum TimelineItem {
    /// Início de um dia, no fuso local.
    Day {
        timestamp_ms: i64,
    },
    /// A partir daqui são mensagens novas.
    NewMessages,
    Message(Arc<Message>),
    Notice {
        id: MessageId,
        who: Person,
        timestamp_ms: i64,
        notice: Notice,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    Created,
    Joined,
    Left,
    Invited(Person),
    InviteDeclined,
    Removed(Person),
    Banned(Person),
    Unbanned(Person),
    RoomRenamed {
        old: Option<Arc<str>>,
        new: Arc<str>,
    },
    TopicChanged(Arc<str>),
    RoomAvatarChanged,
    /// Permissões, acesso, histórico ou endereço.
    SettingsChanged,
    PinsChanged,
    EncryptionEnabled,
    Call(CallOutcome),
    /// `None`: sem nome próprio.
    NameChanged {
        old: Option<Arc<str>>,
        new: Option<Arc<str>>,
    },
    AvatarChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallOutcome {
    /// Em curso ou já encerrada.
    Started,
    /// Ninguém atendeu.
    Missed,
    Declined,
}

/// Resultado de busca ou mensagem fixada.
#[derive(Clone, Debug, PartialEq)]
pub struct FoundMessage {
    pub event: EventId,
    pub sender: Person,
    pub timestamp_ms: i64,
    pub content: PreviewContent,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FoundMessages {
    pub items: Arc<[FoundMessage]>,
    /// Continua a busca. `None` quando toda a conversa foi percorrida.
    pub next: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: MessageId,
    /// `None` até o servidor aceitar a mensagem.
    pub event: Option<EventId>,
    pub sender: Person,
    pub mine: bool,
    pub timestamp_ms: i64,
    pub body: Body,
    pub reply_to: Option<Reply>,
    pub reactions: Arc<[Reaction]>,
    pub edited: bool,
    /// Alteração que o provedor ainda não aceitou. Se ele recusar, a mensagem volta ao que era.
    pub change: Option<Change>,
    pub pinned: bool,
    /// Pessoas citadas. No texto aparecem como `@nome` ou pelo ID.
    pub mentions: Arc<[Person]>,
    pub mentions_me: bool,
    /// Quem leu até esta mensagem, sem esta conta.
    pub read_by: Arc<[Person]>,
    pub delivery: Delivery,
    pub can_edit: bool,
    pub can_delete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// `body` já traz o texto novo.
    Editing,
    /// `body` ainda traz a mensagem.
    Deleting,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Text(Arc<str>),
    Image(Media),
    Video(Media),
    Voice {
        media: Media,
        waveform: Arc<[u8]>,
    },
    File(Media),
    Deleted,
    /// A chave desta mensagem ainda não chegou a este aparelho.
    Undecryptable,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub id: MediaId,
    /// Versão reduzida, quando existe.
    pub thumbnail: Option<MediaId>,
    pub file_name: Arc<str>,
    pub caption: Option<Arc<str>>,
    pub mime: Arc<str>,
    pub size_bytes: Option<u64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub id: MessageId,
    pub event: EventId,
    pub sender: Option<Person>,
    /// `None` enquanto a mensagem original não foi carregada.
    pub preview: Option<PreviewContent>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub key: Arc<str>,
    pub people: Arc<[Person]>,
    pub mine: bool,
    /// O provedor ainda não aceitou a reação desta conta, ou a retirada dela.
    pub pending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Delivery {
    Sending {
        progress_percent: Option<u8>,
    },
    /// Sem conexão. Será enviada quando ela voltar.
    Queued,
    Sent,
    Read {
        by: u32,
    },
    /// Com `ServerUnavailable` o envio continua sendo tentado sozinho.
    Failed(Failure),
}
