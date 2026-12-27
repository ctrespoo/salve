//! Estado da chamada em curso e o retrato publicado à interface.

use super::{
    keys::MediaKey,
    membership::{self, Announced, Member, now_ms},
};
use futures_channel::oneshot;
use matrix_sdk::{
    Room,
    ruma::{OwnedEventId, OwnedRoomId, OwnedUserId},
};
use salve_api::{
    Call, CallPhase, CallQuality, DeviceId, Failure, Outcome, Participant, Person, RemoteShare, RoomId,
    ShareState, TrackId, UserId,
};
use salve_calls::TrackSource;
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

pub(super) type Reply = oneshot::Sender<Result<Outcome, Failure>>;

/// Conexão com um SFU, identificada pelo endereço do serviço de tokens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Link {
    Fetching,
    Connecting,
    Connected,
    Reconnecting,
    /// Caiu; tenta de novo neste instante.
    Waiting {
        at: i64,
    },
    /// É o mesmo SFU de outra conexão, por outro endereço: fica fechada para uma não derrubar a outra.
    Alias,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Retry {
    pub(super) attempts: u32,
}

impl Retry {
    /// Espera crescente, até 30 s.
    pub(super) fn next_delay_ms(&mut self) -> i64 {
        self.attempts = self.attempts.saturating_add(1);
        (1_000_i64 << self.attempts.min(5)).min(30_000)
    }
}

pub(super) struct Track {
    pub(super) connection: String,
    pub(super) identity: String,
    pub(super) source: TrackSource,
    pub(super) muted: bool,
    pub(super) encrypted: bool,
}

/// Desde quando falta a chave de um aparelho e quantas vezes a troca foi tentada de novo.
#[derive(Default)]
pub(super) struct Missing {
    /// `None` depois de a chave chegar.
    pub(super) since: Option<i64>,
    pub(super) retries: usize,
}

/// Prazo e tentativas para a primeira conexão.
const CONNECT_LIMIT_MS: i64 = 30_000;
const CONNECT_ATTEMPTS: u32 = 3;
/// Uma chamada que já conectou insiste por mais tempo.
const RECONNECT_LIMIT_MS: i64 = 2 * 60_000;
/// Quanto a mídia pode faltar sem que a pessoa apareça caída: quem chega publica a participação antes
/// de conectar, e uma reconexão tira e devolve quem estava lá.
pub(super) const ARRIVAL_MS: i64 = 5_000;
/// A falta de chave logo depois de uma entrada é normal: só é mostrada se durar.
const MISSING_AFTER_MS: i64 = 2_000;

/// Volume de quem a pessoa nunca ajustou. Outro aparelho desta conta começa mudo, para não haver eco.
pub(super) fn default_volume(user: &OwnedUserId, me: &OwnedUserId) -> u16 {
    if user == me { 0 } else { 100 }
}

pub(super) struct Active {
    pub(super) generation: u64,
    pub(super) room: Room,
    pub(super) direct: bool,
    pub(super) encrypted: bool,
    pub(super) video: bool,
    pub(super) identity: String,
    /// A pessoa pediu o toque e ele ainda não foi enviado.
    pub(super) ring: bool,
    pub(super) ringing_until: Option<i64>,
    /// Toque enviado por este aparelho, que uma recusa precisa referenciar.
    pub(super) notification: Rc<RefCell<Option<OwnedEventId>>>,
    pub(super) join_reply: Option<Reply>,
    pub(super) announced: Announced,
    /// Há uma escrita da participação em curso.
    pub(super) writing: bool,
    /// Antes deste instante uma escrita que falhou não é repetida.
    pub(super) write_at: i64,
    /// Por que a participação não está publicada.
    pub(super) write_failure: Option<Failure>,
    /// Momento da própria entrada, visto no estado da sala.
    pub(super) joined_ts: Option<i64>,
    /// Quando a entrada começou, para desistir de uma primeira conexão que não vem.
    pub(super) started_ms: i64,
    /// Desde quando uma chamada que já conectou está sem conexão.
    pub(super) lost_since: Option<i64>,
    /// Último motivo de a conexão não vir.
    pub(super) link_failure: Option<Failure>,
    /// Aparelhos cuja mídia chega sem que haja a chave.
    pub(super) missing: HashMap<String, Missing>,

    /// Serviço do SFU em que este aparelho publica.
    pub(super) focus: Option<String>,
    pub(super) links: BTreeMap<String, (Link, Retry)>,
    /// SFU que cada serviço indicou, para reconhecer dois endereços do mesmo.
    pub(super) sfus: HashMap<String, String>,
    /// Vezes que o SFU derrubou uma conexão por identidade repetida.
    pub(super) duplicates: u32,
    /// Conexão e identidade de quem o SFU diz estar lá, e desde quando.
    pub(super) present: HashMap<(String, String), i64>,
    /// Quem falta no SFU por um motivo passageiro (acabou de chegar ou de sumir de lá), e até
    /// quando isso é normal.
    pub(super) arriving: HashMap<String, i64>,
    /// Aparelhos que avisaram não estar ouvindo.
    pub(super) deaf_peers: HashSet<String>,
    pub(super) connected_at_ms: Option<i64>,

    /// Os demais aparelhos, em ordem de entrada.
    pub(super) members: Vec<Member>,
    pub(super) people: HashMap<OwnedUserId, Person>,
    pub(super) had_peers: bool,

    pub(super) key: Option<MediaKey>,
    pub(super) activate_key_at: Option<i64>,
    /// Entrada e índice da chave que cada aparelho já recebeu.
    pub(super) delivered: HashMap<String, (i64, u8)>,
    pub(super) sending_keys: bool,
    pub(super) keys_retry_at: i64,

    /// Estado real do microfone, ou `None` enquanto o motor não responde; o desejo fica em
    /// `microphone_wanted`.
    pub(super) microphone: Option<bool>,
    pub(super) microphone_wanted: bool,
    pub(super) deafened: bool,
    /// O microfone foi desligado por deixar de ouvir, e volta junto.
    pub(super) muted_by_deafen: bool,
    pub(super) camera: Option<TrackId>,
    pub(super) camera_wanted: bool,
    pub(super) share: ShareState,
    pub(super) watching: Option<TrackId>,
    pub(super) tracks: HashMap<TrackId, Track>,
    pub(super) speaking: HashSet<String>,
    pub(super) share_volumes: HashMap<String, u16>,
    pub(super) quality: CallQuality,
    pub(super) problem: Option<Failure>,
    pub(super) published: Option<Arc<Call>>,
}

impl Active {
    pub(super) fn room_id(&self) -> OwnedRoomId {
        self.room.room_id().to_owned()
    }

    fn focus_link(&self) -> Option<&(Link, Retry)> {
        self.focus.as_ref().and_then(|focus| self.links.get(focus))
    }

    /// Há onde publicar: o SFU deste aparelho está conectado.
    pub(super) fn linked(&self) -> bool {
        self.focus_link().is_some_and(|(link, _)| *link == Link::Connected)
    }

    /// Há onde publicar e os outros veem a participação deste aparelho.
    pub(super) fn connected(&self, now: i64) -> bool {
        self.linked() && self.announced.borrow().holds(now)
    }

    /// A mídia já foi aberta nesta conexão. Uma participação que falha por um instante não a fecha.
    pub(super) fn live(&self) -> bool {
        self.linked() && self.connected_at_ms.is_some()
    }

    /// Se o SFU pode dizer que o dono desta participação está lá. Sem a conexão deste aparelho não
    /// há como saber.
    fn reaches(&self, member: &Member) -> bool {
        let service = membership::publishing_focus(member, &self.members);
        let link = service.and_then(|service| self.links.get(service));
        self.linked() && link.is_some_and(|(link, _)| matches!(link, Link::Connected | Link::Alias))
    }

    /// Passou do tempo de esperar pela conexão em que este aparelho publica.
    pub(super) fn gave_up(&mut self, now: i64) -> bool {
        if self.connected(now) {
            self.lost_since = None;
            return false;
        }
        // Com o SFU no ar, a participação que não se confirma tem o prazo de uma reconexão.
        if self.connected_at_ms.is_none() && !self.linked() {
            // Até o token chegar valem os limites dos pedidos.
            if self.focus.is_none() {
                return false;
            }
            let attempts = self.focus_link().map_or(0, |(_, retry)| retry.attempts);
            return now - self.started_ms >= CONNECT_LIMIT_MS || attempts >= CONNECT_ATTEMPTS;
        }
        now - *self.lost_since.get_or_insert(now) >= RECONNECT_LIMIT_MS
    }

    /// Se a mídia desta conexão está chegando.
    fn flows(&self, connection: &str) -> bool {
        self.linked() && self.links.get(connection).is_some_and(|(link, _)| *link == Link::Connected)
    }

    /// `None` enquanto não se sabe. Sem faixa só se diz mudo quem está no SFU há algum tempo: quem
    /// acabou de chegar ainda não publicou.
    fn remote_microphone(&self, identity: &str, now: i64) -> Option<bool> {
        match self.track_of(identity, TrackSource::Microphone) {
            Some((_, track)) => self.flows(&track.connection).then_some(!track.muted),
            None => {
                let settled = self.present.iter().any(|((connection, who), since)| {
                    who == identity && now - since >= ARRIVAL_MS && self.flows(connection)
                });
                settled.then_some(false)
            }
        }
    }

    fn undecryptable(&self, identity: &str, now: i64) -> bool {
        let since = self.missing.get(identity).and_then(|missing| missing.since);
        let missing = since.is_some_and(|since| now - since >= MISSING_AFTER_MS);
        let in_clear = || self.tracks.values().any(|track| track.identity == identity && !track.encrypted);
        self.encrypted && (missing || in_clear())
    }

    fn phase(&self) -> CallPhase {
        match self.focus_link().map(|(link, _)| *link) {
            // Antes da primeira conexão não há o que reconectar.
            _ if self.connected_at_ms.is_none() => CallPhase::Connecting,
            Some(Link::Connected) if !self.connected(now_ms()) => CallPhase::Reconnecting,
            Some(Link::Connected) if self.ringing_until.is_some() && self.members.is_empty() => {
                CallPhase::Ringing
            }
            Some(Link::Connected) => CallPhase::Connected,
            Some(Link::Reconnecting | Link::Waiting { .. } | Link::Fetching) => CallPhase::Reconnecting,
            // O endereço em que se publica nunca é um apelido.
            Some(Link::Connecting | Link::Alias) | None => CallPhase::Connecting,
        }
    }

    pub(super) fn track_of(&self, identity: &str, source: TrackSource) -> Option<(&TrackId, &Track)> {
        self.tracks.iter().find(|(_, track)| track.identity == identity && track.source == source)
    }

    fn participant(
        &self,
        person: Person,
        device: &str,
        identity: &str,
        volumes: &HashMap<OwnedUserId, u16>,
        (user, own_user): (&OwnedUserId, &OwnedUserId),
        known: bool,
    ) -> Participant {
        let me = identity == self.identity;
        let microphone = if me {
            self.microphone.filter(|_| self.connected(now_ms()))
        } else {
            self.remote_microphone(identity, now_ms())
        };
        let camera = if me {
            self.camera.clone()
        } else {
            self.track_of(identity, TrackSource::Camera)
                .filter(|(_, track)| !track.muted)
                .map(|(id, _)| id.clone())
        };
        let default = default_volume(user, own_user);
        // A de outra pessoa só vale enquanto chega.
        let share = (!me)
            .then(|| self.track_of(identity, TrackSource::Screen))
            .flatten()
            .filter(|(_, track)| self.flows(&track.connection))
            .map(|(id, _)| RemoteShare {
                track: id.clone(),
                has_audio: self.track_of(identity, TrackSource::ScreenAudio).is_some(),
                volume_percent: self.share_volumes.get(identity).copied().unwrap_or(default),
            });
        Participant {
            person,
            device: DeviceId::new(device),
            me,
            speaking: self.speaking.contains(identity),
            microphone,
            camera,
            share,
            deafened: if me { self.deafened } else { self.deaf_peers.contains(identity) },
            connected: if me {
                self.connected(now_ms())
            } else {
                !known
                    || self.present.keys().any(|(_, who)| who == identity)
                    || self.arriving.get(identity).is_some_and(|until| now_ms() < *until)
            },
            undecryptable: !me && self.undecryptable(identity, now_ms()),
            // Este aparelho não se ouve: o volume dele não muda com o dos outros da conta.
            volume_percent: if me { 100 } else { volumes.get(user).copied().unwrap_or(default) },
        }
    }

    pub(super) fn snapshot(&self, me: (&OwnedUserId, &str), volumes: &HashMap<OwnedUserId, u16>) -> Call {
        let person = |user: &OwnedUserId| {
            self.people.get(user).cloned().unwrap_or_else(|| Person {
                id: UserId::new(user.as_str()),
                name: user.localpart().into(),
                avatar: None,
            })
        };
        let own = self.participant(person(me.0), me.1, &self.identity, volumes, (me.0, me.0), true);
        let others = self.members.iter().map(|member| {
            let identity = member.identity();
            let users = (&member.user, me.0);
            let (device, known) = (member.device.as_str(), self.reaches(member));
            self.participant(person(&member.user), device, &identity, volumes, users, known)
        });
        Call {
            room: RoomId::new(self.room.room_id().as_str()),
            phase: self.phase(),
            connected_at_ms: self.connected_at_ms,
            participants: std::iter::once(own).chain(others).collect(),
            quality: self.quality,
            encrypted: self.encrypted,
            microphone: self.microphone_wanted,
            deafened: self.deafened,
            share: match &self.share {
                // Sem conexão ninguém vê.
                ShareState::On { .. } if !self.connected(now_ms()) => ShareState::Interrupted,
                share => share.clone(),
            },
            watching: self
                .watching
                .clone()
                .filter(|id| self.tracks.get(id).is_some_and(|track| self.flows(&track.connection))),
            problem: self.problem.clone(),
        }
    }
}
