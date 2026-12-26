use crate::{Failure, MediaId, MessageId, Person, RoomId};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Timeline {
    pub room: RoomId,
    /// Do mais antigo para o mais novo.
    pub items: Arc<[TimelineItem]>,
    pub history: History,
    pub typing: Arc<[Person]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum History {
    Idle,
    Loading,
    /// Não há mensagens mais antigas.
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
    Removed(Person),
    Banned(Person),
    RoomRenamed(Arc<str>),
    TopicChanged(Arc<str>),
    EncryptionEnabled,
    CallStarted,
    ProfileChanged,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Message {
    pub id: MessageId,
    pub sender: Person,
    pub mine: bool,
    pub timestamp_ms: i64,
    pub body: Body,
    pub reply_to: Option<Reply>,
    pub reactions: Arc<[Reaction]>,
    pub edited: bool,
    pub delivery: Delivery,
    pub can_edit: bool,
    pub can_delete: bool,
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
    pub sender: Option<Person>,
    /// `None` enquanto a mensagem original não foi carregada.
    pub preview: Option<crate::PreviewContent>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Reaction {
    pub key: Arc<str>,
    pub count: u32,
    pub mine: bool,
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
    Failed(Failure),
}
