use crate::*;
use std::sync::Arc;

/// Retratos completos: cada evento substitui o anterior do mesmo assunto.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Session(SessionState),
    Connection(Connection),
    Security(Security),
    /// `None` encerra a verificação na interface.
    Verification(Option<Verification>),
    Rooms(Arc<[Arc<Room>]>),
    Communities(Arc<[Arc<Community>]>),
    Members {
        room: RoomId,
        members: Arc<[Member]>,
    },
    Timeline(Arc<Timeline>),
    /// Mensagem nova que merece aviso. Nunca vem do histórico.
    Notify(Notification),
    Call(Option<Arc<Call>>),
    /// A ligação que esta conta fez terminou sem conversa. Vem junto de `Call(None)`.
    CallNotAnswered {
        room: RoomId,
        reason: NotAnswered,
    },
    /// Não foi possível entrar, ou a chamada caiu de vez. Vem junto de `Call(None)`.
    CallFailed {
        room: RoomId,
        failure: Failure,
    },
    /// Pessoas que esta conta ignora.
    Ignored(Arc<[Person]>),
    /// `None` quando para de tocar.
    IncomingCall(Option<IncomingCall>),
    SharePicker(SharePicker),
    MediaDevices(MediaDevices),
    Finished {
        request: RequestId,
        result: Result<Outcome, Failure>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done,
    Provider(Provider),
    Room(RoomId),
    /// Comunidade criada. `missing` são os canais iniciais que o provedor não criou.
    Community {
        id: RoomId,
        missing: Arc<[Arc<str>]>,
    },
    People(Arc<[Person]>),
    RecoveryKey(Secret),
    Link(Arc<str>),
    Media(Arc<[u8]>),
    Messages(FoundMessages),
    Profile(Profile),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub room: RoomId,
    pub room_name: Arc<str>,
    pub sender: Person,
    pub content: PreviewContent,
    pub mention: bool,
}
