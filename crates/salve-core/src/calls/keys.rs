//! Chaves de mídia (E2EE): geração, envio e recebimento por to-device cifrado com Olm.

use crate::error::{self, Result};
use matrix_sdk::{
    Client,
    deserialized_responses::EncryptionInfo,
    ruma::{
        DeviceId, OwnedDeviceId, OwnedUserId, RoomId,
        events::{AnyToDeviceEventContent, ToDeviceEvent, macros::EventContent},
        serde::{Base64, Raw},
    },
};
use matrix_sdk_base::crypto::CollectStrategy;
use serde::{Deserialize, Serialize};
use serde_json::json;

const EVENT_TYPE: &str = "io.element.call.encryption_keys";

/// Depois deste tempo, a entrada de alguém troca a chave: quem chega não lê o que veio antes.
pub(super) const ROTATE_ON_JOIN_AFTER_MS: i64 = 10_000;
/// Espera antes de cifrar com uma chave nova, para ela chegar aos demais.
pub(super) const ACTIVATION_DELAY_MS: i64 = 1_500;

#[derive(Clone, Copy)]
pub(super) struct MediaKey {
    pub(super) index: u8,
    pub(super) bytes: [u8; 32],
    pub(super) created_ms: i64,
}

impl MediaKey {
    pub(super) fn generate(index: u8, now_ms: i64) -> Result<Self> {
        let mut bytes = [0; 32];
        getrandom::fill(&mut bytes).map_err(error::unexpected)?;
        Ok(Self { index, bytes, created_ms: now_ms })
    }
}

#[derive(Clone, Deserialize, Serialize)]
struct WireKey {
    index: u8,
    key: String,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged)]
enum WireKeys {
    One(WireKey),
    Many(Vec<WireKey>),
}

#[derive(Clone, Deserialize, Serialize)]
struct WireMember {
    claimed_device_id: Option<OwnedDeviceId>,
}

#[derive(Clone, Deserialize, Serialize, EventContent)]
#[ruma_event(type = "io.element.call.encryption_keys", kind = ToDevice)]
pub(super) struct CallKeysEventContent {
    room_id: String,
    keys: Option<WireKeys>,
    media_key: Option<WireKey>,
    member: Option<WireMember>,
}

/// Chave recebida de um aparelho, já autenticada pelo Olm.
pub(super) struct Received {
    pub(super) room: String,
    pub(super) user: OwnedUserId,
    pub(super) device: OwnedDeviceId,
    pub(super) keys: Vec<(u8, Vec<u8>)>,
}

/// Valida a origem. Chaves em texto claro são descartadas: qualquer servidor poderia forjá-las.
pub(super) fn accept(
    event: ToDeviceEvent<CallKeysEventContent>,
    encryption: Option<EncryptionInfo>,
) -> Option<Received> {
    let info = encryption.filter(|info| info.sender == event.sender)?;
    let CallKeysEventContent { room_id, keys, media_key, member } = event.content;
    let claimed = member.and_then(|member| member.claimed_device_id);
    let device = match (info.sender_device, claimed) {
        (Some(proven), Some(claimed)) if proven != claimed => return None,
        (Some(proven), _) => proven,
        (None, claimed) => claimed?,
    };
    // O Element Call atual manda as duas formas e lê `media_key` primeiro.
    let keys = match (media_key, keys) {
        (Some(key), _) | (None, Some(WireKeys::One(key))) => vec![key],
        (None, Some(WireKeys::Many(keys))) => keys,
        (None, None) => Vec::new(),
    };
    let keys = keys
        .into_iter()
        .filter_map(|wire| {
            let bytes = Base64::<matrix_sdk::ruma::serde::base64::Standard>::parse(wire.key).ok()?;
            let bytes = bytes.into_inner();
            (bytes.len() >= 16 && bytes.len() <= 64).then_some((wire.index, bytes))
        })
        .collect();
    Some(Received { room: room_id, user: event.sender, device, keys })
}

/// Envia a chave aos aparelhos e devolve os que a receberam.
pub(super) async fn send(
    client: &Client,
    room: &RoomId,
    key: MediaKey,
    targets: Vec<(OwnedUserId, OwnedDeviceId)>,
) -> Vec<(OwnedUserId, OwnedDeviceId)> {
    let Some(own_device) = client.device_id().map(DeviceId::to_owned) else { return Vec::new() };
    let encryption = client.encryption();
    let mut devices = Vec::with_capacity(targets.len());
    for (user, device) in &targets {
        let mut found = encryption.get_device(user, device).await.ok().flatten();
        if found.is_none() {
            // Aparelho ainda desconhecido: pede a lista atual de quem entrou.
            if let Err(error) = encryption.request_user_identity(user).await {
                log::warn!("aparelhos de {user} indisponíveis: {error}");
            }
            found = encryption.get_device(user, device).await.ok().flatten();
        }
        devices.extend(found);
    }
    if devices.is_empty() {
        return Vec::new();
    }
    let encoded = Base64::<matrix_sdk::ruma::serde::base64::Standard, _>::new(key.bytes.to_vec()).encode();
    let media_key = json!({ "index": key.index, "key": encoded });
    let content = json!({
        "room_id": room,
        "media_key": media_key,
        // Clientes anteriores ao `media_key` só leem este.
        "keys": media_key,
        "member": { "claimed_device_id": own_device },
        "session": { "application": "m.call", "call_id": "", "scope": "m.room" },
        "sent_ts": key.created_ms,
    });
    let Ok(raw) = serde_json::value::to_raw_value(&content) else { return Vec::new() };
    let raw = Raw::<AnyToDeviceEventContent>::from_json(raw);
    let sent = encryption
        .encrypt_and_send_raw_to_device(
            devices.iter().collect(),
            EVENT_TYPE,
            raw,
            CollectStrategy::AllDevices,
        )
        .await;
    match sent {
        Ok(failed) => devices
            .iter()
            .map(|device| (device.user_id().to_owned(), device.device_id().to_owned()))
            .filter(|target| !failed.contains(target))
            .collect(),
        Err(error) => {
            log::warn!("chave de mídia não enviada: {error}");
            Vec::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleartext_keys_are_refused() {
        let event = serde_json::from_value::<ToDeviceEvent<CallKeysEventContent>>(json!({
            "type": EVENT_TYPE,
            "sender": "@a:x",
            "content": {
                "room_id": "!sala:x",
                "keys": { "index": 0, "key": "AAAAAAAAAAAAAAAAAAAAAA" },
                "member": { "claimed_device_id": "DEV" },
            },
        }))
        .expect("evento de teste");
        assert!(accept(event, None).is_none());
    }
}
