//! The SDK checks Olm sender keys. Require a device signed by its owner, both
//! when selecting recipients and when accepting the decrypted envelope.
use matrix_sdk::{
    Client,
    deserialized_responses::{AlgorithmInfo, EncryptionInfo, VerificationLevel, VerificationState},
    encryption::identities::Device,
    ruma::{
        OwnedDeviceId, OwnedRoomId, OwnedUserId, UserId,
        events::{AnyToDeviceEventContent, ToDeviceEvent, macros::EventContent},
        serde::Raw,
    },
};
use salve_api::{Availability, FailureKind, SocialSharing};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc;

pub(super) const WINDOW: i64 = 120_000;
const MAX_BYTES: usize = 4096;
const QUEUE: usize = 32;
pub(super) const MAX_DEVICES: usize = 5;
pub(super) const SKEW: i64 = 5_000;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Kind {
    PresenceRequest,
    PresenceSnapshot,
    ProfileRequest,
    ProfileSnapshot,
}

impl Kind {
    pub fn permitted(self, settings: SocialSharing) -> bool {
        match self {
            Self::PresenceRequest | Self::PresenceSnapshot => settings.presence,
            Self::ProfileRequest | Self::ProfileSnapshot => settings.profile,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Packet {
    pub v: u8,
    pub request_id: String,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_id: Option<OwnedRoomId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub availability: Option<Availability>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub profile: Option<Value>,
}

impl Packet {
    pub fn valid(&self, kind: Kind, now: i64) -> bool {
        let duration = self.expires_at_ms.saturating_sub(self.issued_at_ms);
        self.v == 1
            && self.request_id.len() == 32
            && self.request_id.bytes().all(|c| c.is_ascii_hexdigit())
            && (1..=WINDOW).contains(&duration)
            && self.issued_at_ms <= now.saturating_add(SKEW)
            && now < self.expires_at_ms
            && match kind {
                Kind::PresenceRequest | Kind::ProfileRequest => {
                    self.room_id.is_some() && self.availability.is_none() && self.profile.is_none()
                }
                Kind::PresenceSnapshot => {
                    self.room_id.is_none()
                        && self.profile.is_none()
                        && self.availability.is_some_and(|mode| mode != Availability::Invisible)
                }
                Kind::ProfileSnapshot => {
                    self.room_id.is_none()
                        && self.availability.is_none()
                        && self.profile.as_ref().is_some_and(Value::is_object)
                }
            }
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Ord, PartialOrd)]
pub(super) struct Endpoint {
    pub id: OwnedDeviceId,
    pub key: String,
}

fn trusted_device(device: &Device) -> bool {
    !device.is_deleted()
        && !device.is_blacklisted()
        && device.curve25519_key().is_some()
        && device.is_cross_signed_by_owner()
}

impl Endpoint {
    pub fn matches(&self, device: &Device) -> bool {
        self.id == device.device_id()
            && device.curve25519_key().is_some_and(|key| self.key == key.to_base64())
    }

    fn from_device(device: &Device) -> Option<Self> {
        if !trusted_device(device) {
            return None;
        }
        Some(Self { id: device.device_id().to_owned(), key: device.curve25519_key()?.to_base64() })
    }
}

pub(super) struct Incoming {
    pub sender: OwnedUserId,
    pub endpoint: Endpoint,
    pub kind: Kind,
    pub packet: Packet,
}

fn authenticate(sender: &UserId, info: Option<EncryptionInfo>) -> Option<Endpoint> {
    let info = info?;
    if info.sender != sender
        || info.forwarder.is_some()
        || !matches!(
            info.verification_state,
            VerificationState::Verified
                | VerificationState::Unverified(VerificationLevel::UnverifiedIdentity)
        )
    {
        return None;
    }
    let AlgorithmInfo::OlmV1Curve25519AesSha2 { curve25519_public_key_base64: key } = info.algorithm_info
    else {
        return None;
    };
    Some(Endpoint { id: info.sender_device?, key })
}

fn enqueue(
    tx: &mpsc::Sender<Incoming>,
    kind: Kind,
    sender: OwnedUserId,
    info: Option<EncryptionInfo>,
    raw: &str,
) {
    // Never wait on the sync task or parse another body when the queue is full.
    if raw.len() <= MAX_BYTES
        && let Ok(slot) = tx.try_reserve()
        && let Some(endpoint) = authenticate(&sender, info)
        && let Ok(packet) = serde_json::from_str::<Packet>(raw)
        && packet.valid(kind, crate::rooms::now_ms())
    {
        slot.send(Incoming { sender, endpoint, kind, packet });
    }
}

macro_rules! events {
    ($($name:ident, $content:ident => $ty:literal),+) => {
        $(
            #[derive(Clone, Deserialize, Serialize, EventContent)]
            #[ruma_event(type = $ty, kind = ToDevice)]
            #[serde(transparent)]
            struct $content {
                content: Box<serde_json::value::RawValue>,
            }
        )+

        impl Kind {
            fn name(self) -> &'static str {
                match self { $( Self::$name => $ty, )+ }
            }
        }

        pub(super) fn listen(
            client: &Client,
            sharing: tokio::sync::watch::Receiver<SocialSharing>,
        ) -> mpsc::Receiver<Incoming> {
            let (tx, rx) = mpsc::channel(QUEUE);
            $({
                let tx = tx.clone();
                let sharing = sharing.clone();
                client.add_event_handler(move |event: ToDeviceEvent<$content>, info: Option<EncryptionInfo>| {
                    let kind = Kind::$name;
                    if kind.permitted(*sharing.borrow()) {
                        enqueue(&tx, kind, event.sender, info, event.content.content.get());
                    }
                    async {}
                });
            })+
            rx
        }
    };
}

events!(
    PresenceRequest, PresenceRequestEventContent => "io.github.ctrespoo.salve.presence.request",
    PresenceSnapshot, PresenceSnapshotEventContent => "io.github.ctrespoo.salve.presence.snapshot",
    ProfileRequest, ProfileRequestEventContent => "io.github.ctrespoo.salve.profile.request",
    ProfileSnapshot, ProfileSnapshotEventContent => "io.github.ctrespoo.salve.profile.snapshot"
);

pub(super) async fn devices(
    client: &Client,
    user: &UserId,
    discover: bool,
) -> Result<Vec<Device>, FailureKind> {
    let encryption = client.encryption();
    let mut devices = encryption.get_user_devices(user).await.map_err(|e| crate::error::kind(&e))?;
    if discover && devices.devices().next().is_none() {
        encryption.request_user_identity(user).await.map_err(|e| crate::error::kind(&e))?;
        devices = encryption.get_user_devices(user).await.map_err(|e| crate::error::kind(&e))?;
    }
    let Some(identity) = encryption.get_user_identity(user).await.ok().flatten() else { return Ok(vec![]) };
    // The SDK may claim one-time keys for *all* devices of a recipient even
    // when sending to one device. Bound that work before starting a claim.
    if identity.has_verification_violation() || devices.keys().take(MAX_DEVICES + 1).count() > MAX_DEVICES {
        return Ok(vec![]);
    }
    let mut trusted: Vec<_> = devices.devices().filter(trusted_device).collect();
    trusted.sort_unstable_by(|a, b| a.device_id().cmp(b.device_id()));
    Ok(trusted)
}

pub(super) async fn send(
    client: &Client,
    recipients: &[Device],
    kind: Kind,
    packet: &Packet,
) -> Result<Vec<Endpoint>, FailureKind> {
    let json = serde_json::value::to_raw_value(packet).map_err(|_| FailureKind::Unexpected)?;
    if recipients.is_empty()
        || recipients.len() > MAX_DEVICES
        || json.get().len() > MAX_BYTES
        || !packet.valid(kind, crate::rooms::now_ms())
    {
        return Err(FailureKind::PermissionDenied);
    }
    let failures = client
        .encryption()
        .encrypt_and_send_raw_to_device(
            recipients.iter().collect(),
            kind.name(),
            Raw::<AnyToDeviceEventContent>::from_json(json),
            matrix_sdk_base::crypto::CollectStrategy::IdentityBasedStrategy,
        )
        .await
        .map_err(|e| crate::error::kind(&e))?;
    addressed(recipients, &failures)
}

/// A missing key on one signed device must not invalidate a reply from
/// another. The SDK reports failed targets, not delivery confirmations.
fn addressed(
    recipients: &[Device],
    failures: &[(OwnedUserId, OwnedDeviceId)],
) -> Result<Vec<Endpoint>, FailureKind> {
    let sent: Vec<_> = recipients
        .iter()
        .filter(|d| !failures.iter().any(|(user, id)| user == d.user_id() && id == d.device_id()))
        .filter_map(Endpoint::from_device)
        .collect();
    if sent.is_empty() { Err(FailureKind::ServerUnavailable) } else { Ok(sent) }
}

#[cfg(test)]
mod tests;
