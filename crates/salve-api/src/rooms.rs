use crate::{CallOutcome, EventId, MediaId, RoomId, UserId};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub id: UserId,
    pub name: Arc<str>,
    pub avatar: Option<MediaId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Online,
    Away,
    Offline,
    /// O provedor não informa presença.
    Unknown,
}

/// Conversa, grupo ou canal do qual a pessoa participa ou para o qual foi convidada.
#[derive(Clone, Debug, PartialEq)]
pub struct Room {
    pub id: RoomId,
    pub name: Arc<str>,
    pub topic: Option<Arc<str>>,
    pub avatar: Option<MediaId>,
    pub kind: RoomKind,
    pub membership: Membership,
    pub encryption: Encryption,
    /// Mensagens e chamadas perdidas.
    pub unread: u32,
    pub mentions: u32,
    /// A pessoa marcou a conversa como não lida, sem haver mensagem nova.
    pub marked_unread: bool,
    pub favourite: bool,
    pub notify: NotifyMode,
    /// `None` quando a regra da sala não corresponde a nenhuma opção do Salve.
    pub access: Option<Access>,
    pub history: Option<HistoryAccess>,
    pub pinned: Arc<[EventId]>,
    pub latest: Option<Preview>,
    /// Ordena a lista. Sem mensagens, é quando a pessoa entrou ou foi convidada.
    pub active_ms: i64,
    pub member_count: u32,
    pub permissions: Permissions,
    /// Chamada em curso, mesmo que esta conta não participe dela.
    pub call: Option<RoomCall>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RoomKind {
    Direct {
        with: Person,
        presence: Presence,
    },
    Group,
    Text,
    /// Só responsáveis publicam.
    Announcements,
    Voice,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Membership {
    Joined,
    Invited { by: Option<Person> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encryption {
    Encrypted,
    NotEncrypted,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preview {
    pub sender: Option<Person>,
    pub mine: bool,
    pub content: PreviewContent,
    pub timestamp_ms: i64,
    /// Mensagem desta conta que o provedor ainda não aceitou.
    pub pending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PreviewContent {
    Text(Arc<str>),
    Image,
    Video,
    Voice { duration_ms: u64 },
    File(Arc<str>),
    Call(CallOutcome),
    Deleted,
    Undecryptable,
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoomCall {
    pub started_ms: Option<i64>,
    pub participants: Arc<[RoomCallMember]>,
}

/// Fora da chamada só se conhece a presença. `sharing` é preenchido quando os clientes informam.
#[derive(Clone, Debug, PartialEq)]
pub struct RoomCallMember {
    pub person: Person,
    pub sharing: Option<bool>,
}

/// O que esta conta pode fazer na sala. Vem das permissões reais do servidor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Permissions {
    pub send: bool,
    pub invite: bool,
    pub redact_others: bool,
    pub kick: bool,
    pub ban: bool,
    pub change_roles: bool,
    pub change_settings: bool,
    pub manage_channels: bool,
    pub join_call: bool,
    pub enable_encryption: bool,
    pub pin: bool,
    /// Citar a sala inteira.
    pub mention_everyone: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyMode {
    All,
    MentionsOnly,
    Muted,
}

/// A partir de quando um novo participante lê a conversa.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryAccess {
    /// Tudo, para quem participa.
    Everything,
    SinceInvited,
    SinceJoined,
    /// Tudo, até para quem não participa.
    Anyone,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub person: Person,
    pub presence: Presence,
    pub ignored: bool,
    /// A identidade desta pessoa foi confirmada por esta conta.
    pub verified: bool,
    pub shared_rooms: Arc<[RoomId]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Community {
    pub id: RoomId,
    pub name: Arc<str>,
    pub topic: Option<Arc<str>>,
    pub avatar: Option<MediaId>,
    pub membership: Membership,
    pub access: Option<Access>,
    pub member_count: u32,
    pub permissions: Permissions,
    /// Na ordem definida pelos responsáveis.
    pub categories: Arc<[Category]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Category {
    /// `None` reúne os canais sem categoria.
    pub id: Option<RoomId>,
    pub name: Arc<str>,
    pub channels: Arc<[Channel]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub id: RoomId,
    pub name: Arc<str>,
    pub kind: ChannelKind,
    pub access: ChannelAccess,
    pub restricted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelKind {
    Text,
    Announcements,
    Voice,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelAccess {
    /// Os detalhes estão na [`Room`] de mesmo ID.
    Joined,
    CanJoin,
    /// Visível, mas exige convite.
    NeedsInvite,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub person: Person,
    pub role: Role,
    pub presence: Presence,
    pub state: MemberState,
    /// Esta conta tem autoridade sobre a pessoa nesta sala.
    pub can_moderate: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberState {
    Joined,
    Invited,
    Banned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Member,
    Moderator,
    Admin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Todos da comunidade entram.
    Community,
    InviteOnly,
    Public,
}
