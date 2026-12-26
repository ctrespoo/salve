//! Participação MatrixRTC em estado da sala (`org.matrix.msc3401.call.member`), no modo
//! compatível com o Element Call: leitura, validação, publicação e saída adiada (MSC4140).

use super::{lease, lease::Lease, transport};
use crate::error::{self, Result};
use matrix_sdk::{
    Client, Room,
    config::RequestConfig,
    deserialized_responses::RawAnySyncOrStrippedState,
    ruma::{
        MilliSecondsSinceUnixEpoch, OwnedDeviceId, OwnedUserId, UserId,
        api::client::delayed_events::{
            DelayParameters, delayed_state_event, update_delayed_event::UpdateAction,
        },
        events::{StateEventType, call::member::CallMemberEventContent},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashSet, rc::Rc, time::Duration};

pub(super) const EVENT_TYPE: &str = "org.matrix.msc3401.call.member";

/// Validade anunciada quando o servidor cuida da saída de quem sumiu.
const EXPIRES_MS: i64 = 4 * 60 * 60 * 1000;
/// Sem eventos adiados a validade é curta, para um aparelho que caiu não ficar horas na chamada.
const SHORT_EXPIRES_MS: i64 = 5 * 60 * 1000;
/// Renova a participação esta margem antes de vencer.
const RENEW_MARGIN_MS: i64 = 2 * 60 * 1000;

pub(super) fn now_ms() -> i64 {
    i64::from(MilliSecondsSinceUnixEpoch::now().0)
}

/// Participação válida de um aparelho.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Member {
    pub(super) user: OwnedUserId,
    pub(super) device: OwnedDeviceId,
    /// Momento da entrada. Muda quando o aparelho sai e volta.
    pub(super) joined_ts: i64,
    /// Quando a participação vence sozinha, sem evento algum.
    pub(super) expires_at: i64,
    /// Serviço de tokens do SFU preferido por este aparelho.
    pub(super) focus: Option<String>,
    /// Publica no SFU da participação mais antiga, e não no próprio.
    follows_oldest: bool,
}

impl Member {
    pub(super) fn identity(&self) -> String {
        identity(&self.user, self.device.as_str())
    }
}

/// Identidade no SFU no modo compatível: a mesma que o serviço de tokens põe no token.
pub(super) fn identity(user: &UserId, device: &str) -> String {
    format!("{user}:{device}")
}

/// SFU em que um aparelho publica. `members` precisa estar em ordem de entrada.
pub(super) fn publishing_focus<'a>(member: &'a Member, members: &'a [Member]) -> Option<&'a str> {
    let source = if member.follows_oldest { members.first().unwrap_or(member) } else { member };
    source.focus.as_deref()
}

/// Foco obrigatório quando a chamada em curso segue o aparelho mais antigo.
pub(super) fn forced_focus(members: &[Member]) -> Option<&str> {
    members.first().filter(|oldest| oldest.follows_oldest)?.focus.as_deref()
}

#[derive(Deserialize)]
struct StateEvent {
    sender: OwnedUserId,
    state_key: String,
    #[serde(default)]
    origin_server_ts: i64,
    content: Content,
}

#[derive(Deserialize)]
struct Content {
    application: Option<String>,
    call_id: Option<String>,
    device_id: Option<OwnedDeviceId>,
    created_ts: Option<i64>,
    expires: Option<i64>,
    focus_active: Option<Value>,
    #[serde(default)]
    foci_preferred: Vec<Value>,
}

fn parse(event: StateEvent, now: i64) -> Option<Member> {
    let StateEvent { sender, state_key, origin_server_ts, content } = event;
    let device = content.device_id?;
    let call = content.application.as_deref() == Some("m.call")
        && content.call_id.as_deref().is_none_or(str::is_empty);
    // A chave de estado nomeia o dono: ninguém anuncia participação em nome de outro.
    let key = state_key.strip_prefix('_').unwrap_or(&state_key);
    let owned = key.strip_prefix(sender.as_str()).is_some_and(|rest| rest.starts_with('_'));
    let joined_ts = content.created_ts.unwrap_or(origin_server_ts);
    let expires_at = joined_ts.saturating_add(content.expires.unwrap_or(EXPIRES_MS));
    let expired = expires_at <= now;
    if !call || !owned || expired || device.as_str().is_empty() {
        return None;
    }
    let follows_oldest =
        content.focus_active.as_ref().and_then(|focus| focus.get("focus_selection")).and_then(Value::as_str)
            != Some("multi_sfu");
    let focus = content.foci_preferred.iter().find_map(|focus| {
        let kind = focus.get("type").and_then(Value::as_str)?;
        let url = focus.get("livekit_service_url").and_then(Value::as_str)?;
        matches!(kind, "livekit" | "m.livekit").then(|| url.to_owned())
    });
    Some(Member { user: sender, device, joined_ts, expires_at, focus, follows_oldest })
}

/// Participações válidas da sala, da mais antiga para a mais nova.
pub(super) async fn read(room: &Room) -> Result<Vec<Member>> {
    let events = room.get_state_events(StateEventType::CallMember).await.map_err(error::storage)?;
    let now = now_ms();
    let mut members: Vec<Member> = events
        .iter()
        .filter_map(|event| match event {
            RawAnySyncOrStrippedState::Sync(raw) => serde_json::from_str::<StateEvent>(raw.json().get()).ok(),
            RawAnySyncOrStrippedState::Stripped(_) => None,
        })
        .filter_map(|event| parse(event, now))
        .collect();
    members.sort_by(|a, b| (a.joined_ts, &a.user, &a.device).cmp(&(b.joined_ts, &b.user, &b.device)));
    // O mesmo aparelho sob duas chaves de estado conta uma vez.
    let mut seen = HashSet::new();
    members.retain(|member| seen.insert((member.user.clone(), member.device.clone())));
    Ok(members)
}

/// Escreve a participação deste aparelho no servidor.
#[derive(Clone)]
pub(super) struct Own {
    client: Client,
    pub(super) room: Room,
    device: OwnedDeviceId,
    state_key: String,
    /// Serviço de tokens anunciado. Vazio até ser escolhido.
    pub(super) focus: String,
    video: bool,
}

/// O que foi publicado e precisa ser renovado.
#[derive(Clone, Debug)]
pub(super) struct Published {
    pub(super) event_id: String,
    /// Quando reenviar o estado para a validade não vencer.
    pub(super) renew_at: i64,
}

/// Resposta a um reinício da saída adiada.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Restart {
    Accepted,
    /// A saída adiada já não existe: disparou ou foi descartada.
    Gone,
    /// Sem resposta. A saída marcada continua valendo.
    Lost,
}

impl Own {
    pub(super) fn new(client: Client, room: Room, video: bool) -> Result<Self> {
        let (Some(user), Some(device)) = (client.user_id(), client.device_id()) else {
            return Err(salve_api::Failure::new(
                salve_api::FailureKind::SessionExpired,
                "conta desconectada",
            ));
        };
        let version = room.create_content().map(|content| content.room_version.to_string());
        let unprefixed = version.is_some_and(|v| v.contains("msc3757") || v.contains("msc3779"));
        let prefix = if unprefixed { "" } else { "_" };
        let state_key = format!("{prefix}{user}_{device}_m.call");
        let device = device.to_owned();
        Ok(Self { client, room, device, state_key, focus: String::new(), video })
    }

    fn content(&self, created_ts: Option<i64>, expires: i64) -> Value {
        let mut content = json!({
            "application": "m.call",
            "call_id": "",
            "scope": "m.room",
            "device_id": self.device,
            "expires": expires,
            "focus_active": { "type": "livekit", "focus_selection": "multi_sfu" },
            "foci_preferred": [{
                "type": "livekit",
                "livekit_service_url": self.focus,
                "livekit_alias": self.room.room_id(),
            }],
            "m.call.intent": if self.video { "video" } else { "audio" },
        });
        if let Some(created_ts) = created_ts {
            content["created_ts"] = created_ts.into();
        }
        content
    }

    /// Marca a saída adiada. `None` quando o servidor não a oferece ou não respondeu.
    async fn schedule_leave(&self) -> Option<String> {
        let request = delayed_state_event::msc4140::Request::new(
            self.room.room_id().to_owned(),
            self.state_key.clone(),
            DelayParameters::Timeout { timeout: Duration::from_millis(lease::LEAVE_DELAY_MS.unsigned_abs()) },
            &CallMemberEventContent::new_empty(None),
        );
        let response = match request {
            Ok(request) => self
                .client
                .send(request)
                .with_request_config(transport::request_config())
                .await
                .map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        response
            .inspect_err(|error| log::info!("servidor sem saída adiada: {error}"))
            .ok()
            .map(|response| response.delay_id)
    }

    /// Envia o estado. `leaves`: há uma saída adiada cuidando de quem sumir.
    async fn publish(&self, joined_ts: Option<i64>, leaves: bool) -> Result<Published> {
        let now = now_ms();
        let lifetime = if leaves { EXPIRES_MS } else { SHORT_EXPIRES_MS };
        let expires = now.saturating_sub(joined_ts.unwrap_or(now)).max(0) + lifetime;
        let content = self.content(joined_ts, expires);
        let sent = self
            .room
            .send_state_event_raw(EVENT_TYPE, &self.state_key, content)
            .with_request_config(transport::request_config())
            .await;
        let event_id = sent.map_err(transport::sdk_failure)?.event_id.to_string();
        Ok(Published { event_id, renew_at: now + lifetime - RENEW_MARGIN_MS })
    }

    /// Adia de novo a saída.
    pub(super) async fn restart_delay(&self, delay_id: String) -> Restart {
        // Repetir não adianta: o próximo reinício já vem.
        let limit = Duration::from_millis(lease::LEAVE_DELAY_MS.unsigned_abs());
        let config = RequestConfig::new().timeout(limit).disable_retry();
        match self.client.update_delayed_event(delay_id, UpdateAction::Restart, Some(config)).await {
            Ok(_) => Restart::Accepted,
            Err(error) => {
                log::warn!("a saída adiada não foi renovada: {error}");
                match error.client_api_error_kind() {
                    Some(matrix_sdk::ruma::api::error::ErrorKind::NotFound) => Restart::Gone,
                    _ => Restart::Lost,
                }
            }
        }
    }

    pub(super) async fn cancel(&self, delay_id: String) {
        let config = Some(transport::request_config());
        if let Err(error) = self.client.update_delayed_event(delay_id, UpdateAction::Cancel, config).await {
            log::debug!("saída adiada não cancelada: {error}");
        }
    }

    pub(super) async fn remove(&self, delay_id: Option<String>) {
        let sent = self
            .room
            .send_state_event_raw(EVENT_TYPE, &self.state_key, json!({}))
            .with_request_config(transport::request_config())
            .await;
        match sent {
            Ok(_) => {
                if let Some(id) = delay_id {
                    self.cancel(id).await;
                }
            }
            Err(error) => {
                log::warn!("a saída da chamada não foi enviada: {error}");
                if let Some(id) = delay_id {
                    // Sem o estado, resta disparar a saída já marcada.
                    let config = Some(transport::request_config());
                    let _ = self.client.update_delayed_event(id, UpdateAction::Send, config).await;
                }
            }
        }
    }
}

/// A participação deste aparelho na chamada em curso, compartilhada com as tarefas que a escrevem.
pub(super) struct Announcement {
    pub(super) own: Own,
    pub(super) published: Option<Published>,
    pub(super) lease: Option<Lease>,
    /// Algum estado já foi enviado: sair precisa apagá-lo.
    pub(super) sent: bool,
    /// Saiu: nada mais é publicado.
    pub(super) left: bool,
}

pub(super) type Announced = Rc<RefCell<Announcement>>;

impl Announcement {
    pub(super) fn new(own: Own) -> Announced {
        let new = Self { own, published: None, lease: None, sent: false, left: false };
        Rc::new(RefCell::new(new))
    }

    /// A participação está no ar: foi aceita, não venceu e a saída adiada com certeza não disparou.
    pub(super) fn holds(&self, now: i64) -> bool {
        self.published.as_ref().is_some_and(|published| now < published.renew_at + RENEW_MARGIN_MS)
            && self.lease.as_ref().is_none_or(|lease| lease.alive(now))
    }
}

/// Marca a saída adiada e passa a cuidar dela.
pub(super) async fn arm(announced: &Announced) {
    let own = announced.borrow().own.clone();
    let asked = now_ms();
    let Some(id) = own.schedule_leave().await else { return };
    if announced.borrow().left {
        // Senão ela tiraria uma entrada feita logo em seguida.
        own.cancel(id).await;
    } else {
        announced.borrow_mut().lease = Some(Lease::new(id, asked));
    }
}

/// Publica ou renova a participação. A saída adiada é marcada antes, para nenhuma queda deixá-la
/// para trás. `joined_ts` preserva o momento da entrada em renovações.
///
/// Quem chama escreve uma participação de cada vez.
pub(super) async fn write(announced: &Announced, joined_ts: Option<i64>) -> Result<()> {
    if announced.borrow().lease.is_none() {
        arm(announced).await;
    }
    let (own, leaves) = {
        let mut current = announced.borrow_mut();
        if current.left {
            return Ok(());
        }
        current.sent = true;
        (current.own.clone(), current.lease.is_some())
    };
    let published = own.publish(joined_ts, leaves).await?;
    let mut current = announced.borrow_mut();
    // A saída adiada que disparou com o estado a caminho pode tê-lo apagado: publica de novo.
    if !leaves || current.lease.is_some() {
        current.published = Some(published);
    }
    Ok(())
}

/// Desfaz o que foi enviado. Quem chama marca `left` antes e espera a escrita em curso.
pub(super) async fn withdraw(announced: &Announced) {
    let (own, delay_id, sent) = {
        let mut current = announced.borrow_mut();
        current.published = None;
        (current.own.clone(), current.lease.take().map(|lease| lease.id), current.sent)
    };
    if sent {
        own.remove(delay_id).await;
    } else if let Some(id) = delay_id {
        own.cancel(id).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(sender: &str, state_key: &str, content: Value) -> StateEvent {
        let value = json!({
            "sender": sender,
            "state_key": state_key,
            "origin_server_ts": 1_000,
            "content": content,
        });
        serde_json::from_value(value).expect("evento de teste")
    }

    fn content(selection: &str) -> Value {
        json!({
            "application": "m.call",
            "call_id": "",
            "device_id": "DEV",
            "expires": 10_000,
            "focus_active": { "type": "livekit", "focus_selection": selection },
            "foci_preferred": [{ "type": "livekit", "livekit_service_url": "https://sfu.example" }],
        })
    }

    #[test]
    fn membership_is_validated() {
        let member = parse(event("@a:x", "_@a:x_DEV_m.call", content("multi_sfu")), 2_000);
        let member = member.expect("válido");
        assert_eq!(member.identity(), "@a:x:DEV");
        assert_eq!(member.focus.as_deref(), Some("https://sfu.example"));
        // Vencido, em nome de outro e saída.
        assert!(parse(event("@a:x", "_@a:x_DEV_m.call", content("multi_sfu")), 20_000).is_none());
        assert!(parse(event("@b:x", "_@a:x_DEV_m.call", content("multi_sfu")), 2_000).is_none());
        assert!(parse(event("@a:x", "_@a:x_DEV_m.call", json!({})), 2_000).is_none());
    }

    #[test]
    fn oldest_membership_decides_the_focus_when_it_asks_to() {
        let mut oldest =
            parse(event("@a:x", "_@a:x_DEV_m.call", content("oldest_membership")), 2_000).expect("válido");
        oldest.focus = Some("https://old.example".into());
        let newer = parse(event("@b:x", "_@b:x_DEV_m.call", content("multi_sfu")), 2_000).expect("válido");
        let members = [oldest, newer];
        assert_eq!(forced_focus(&members), Some("https://old.example"));
        assert_eq!(publishing_focus(&members[1], &members), Some("https://sfu.example"));
    }
}
