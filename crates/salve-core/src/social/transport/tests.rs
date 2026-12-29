use super::*;
use matrix_sdk::ruma::{room_id, user_id};

fn request(now: i64) -> Packet {
    Packet {
        v: 1,
        request_id: crate::session::random_hex::<16>().unwrap(),
        issued_at_ms: now,
        expires_at_ms: now + WINDOW,
        room_id: Some(room_id!("!test:localhost").to_owned()),
        availability: None,
        profile: None,
    }
}

#[test]
fn rejects_plaintext_wrong_kind_expiry_and_invalid_intervals() {
    assert!(authenticate(user_id!("@lab:localhost"), None).is_none());
    let mut p = request(10_000);
    assert!(p.valid(Kind::PresenceRequest, 10_000));
    assert!(!p.valid(Kind::PresenceSnapshot, 10_000));
    assert!(!p.valid(Kind::ProfileRequest, 4_999));
    assert!(!p.valid(Kind::ProfileRequest, 130_000));
    p.expires_at_ms += 1;
    assert!(!p.valid(Kind::PresenceRequest, 10_000));
    p.expires_at_ms -= 1;
    p.v = 2;
    assert!(!p.valid(Kind::PresenceRequest, 10_000));
    p.v = 1;
    p.request_id.clear();
    assert!(!p.valid(Kind::PresenceRequest, 10_000));
}

#[test]
fn queue_rejects_bad_metadata_untrusted_bodies_and_overflow() {
    let user = user_id!("@lab:localhost");
    let info = EncryptionInfo {
        sender: user.to_owned(),
        sender_device: Some("device".into()),
        forwarder: None,
        algorithm_info: AlgorithmInfo::OlmV1Curve25519AesSha2 {
            curve25519_public_key_base64: "test-key".into(),
        },
        verification_state: VerificationState::Verified,
    };
    let (tx, mut rx) = mpsc::channel(QUEUE);
    let push = |meta, raw: &str| enqueue(&tx, Kind::PresenceRequest, user.to_owned(), meta, raw);
    let packet = request(crate::rooms::now_ms());
    let body = serde_json::to_string(&packet).unwrap();
    let mut spoofed = serde_json::to_value(&packet).unwrap();
    spoofed["sender_device"] = "claimed".into();
    push(None, &body);
    push(Some(info.clone()), &spoofed.to_string());
    push(Some(info.clone()), &format!("{body:MAX_BYTES$} "));
    push(Some(EncryptionInfo { sender_device: None, ..info.clone() }), &body);
    push(Some(EncryptionInfo { sender: user_id!("@other:localhost").into(), ..info.clone() }), &body);
    push(
        Some(EncryptionInfo {
            verification_state: VerificationState::Unverified(VerificationLevel::UnsignedDevice),
            ..info.clone()
        }),
        &body,
    );
    assert!(rx.is_empty());
    for _ in 0..1000 {
        push(Some(info.clone()), &body);
    }
    assert_eq!(rx.len(), QUEUE);
    assert_eq!(rx.try_recv().unwrap().packet.request_id, packet.request_id);
    push(Some(info), &body);
    assert_eq!(rx.len(), QUEUE);
}

#[cfg(windows)]
#[test]
#[ignore = "requires infra/dev/social.ps1"]
fn targeted_olm_round_trip() {
    use matrix_sdk::{config::SyncSettings, encryption::EncryptionSettings};
    use serde_json::json;
    use std::time::Duration;
    const LAB: &str = "http://127.0.0.1:18018";
    const PASSWORD: &str = "lab-only-password123";
    async fn sync(client: &Client) -> matrix_sdk::sync::SyncResponse {
        client.sync_once(SyncSettings::default().timeout(Duration::from_millis(200))).await.unwrap()
    }
    async fn login(user: &str, new: bool) -> Client {
        if new {
            let res = matrix_sdk::reqwest::Client::new()
                .post(format!("{LAB}/_matrix/client/v3/register"))
                .header("Content-Type", "application/json")
                .body(
                    json!({"username":user,"password":PASSWORD,"inhibit_login":true,
                             "auth":{"type":"m.login.dummy"}})
                    .to_string(),
                )
                .send()
                .await
                .unwrap();
            assert!(res.status().is_success(), "registration {}", res.status());
        }
        let client = Client::builder()
            .homeserver_url(LAB)
            .with_encryption_settings(EncryptionSettings {
                auto_enable_cross_signing: true,
                ..Default::default()
            })
            .build()
            .await
            .unwrap();
        client.matrix_auth().login_username(user, PASSWORD).send().await.unwrap();
        client.encryption().wait_for_e2ee_initialization_tasks().await;
        sync(&client).await;
        client
    }
    async fn metrics(label: &str) {
        let data = matrix_sdk::reqwest::Client::new()
            .delete(format!("{LAB}/metrics"))
            .send()
            .await
            .unwrap()
            .bytes()
            .await
            .unwrap();
        if !label.is_empty() {
            println!("{label}: {}", serde_json::from_slice::<Value>(&data).unwrap());
        }
    }
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let tag = crate::session::random_hex::<8>().unwrap();
        let account = format!("alpha{tag}");
        let a = login(&account, true).await;
        let other = login(&account, false).await;
        let b = login(&format!("beta{tag}"), true).await;
        let (_tx, sharing) = tokio::sync::watch::channel(SocialSharing { presence: true, profile: true });
        let mut responses = listen(&a, sharing.clone());
        // The second session starts with a standard SDK and no Salve handlers.
        let mut requests = listen(&b, sharing.clone());
        let fields = a.homeserver_capabilities().extended_profile_fields().await.unwrap();
        assert!(
            !fields.can_set_field(&matrix_sdk::ruma::profile::ProfileFieldName::from(crate::profile::FIELD))
        );
        metrics("").await;
        for client in [&b, &a, &other] {
            sync(client).await;
        }
        metrics("baseline").await;
        let targets = devices(&a, b.user_id().unwrap(), true).await.unwrap();
        let mut reply = devices(&b, a.user_id().unwrap(), true).await.unwrap();
        assert_eq!(targets.len(), 1);
        assert_eq!(reply.len(), 1, "unsigned session must be excluded");
        assert_eq!(b.encryption().get_user_devices(a.user_id().unwrap()).await.unwrap().devices().count(), 2);
        let mut packet = request(crate::rooms::now_ms());
        send(&a, &targets, Kind::PresenceRequest, &packet).await.unwrap();
        sync(&b).await;
        let incoming = requests.try_recv().unwrap();
        assert_eq!(incoming.kind, Kind::PresenceRequest);
        assert_eq!(incoming.sender, a.user_id().unwrap());
        assert_eq!(incoming.endpoint.id, a.device_id().unwrap());
        assert_eq!(incoming.packet.request_id, packet.request_id);
        reply.retain(|d| incoming.endpoint.matches(d));
        packet.room_id = None;
        packet.availability = Some(Availability::Away);
        send(&b, &reply, Kind::PresenceSnapshot, &packet).await.unwrap();
        sync(&a).await;
        let excluded = sync(&other).await;
        assert!(excluded.to_device.is_empty());
        let response = responses.try_recv().unwrap();
        assert_eq!(response.endpoint.id, b.device_id().unwrap());
        assert_eq!(response.kind, Kind::PresenceSnapshot);
        assert_eq!(response.packet.request_id, packet.request_id);
        metrics("round trip").await;
        // While disconnected no sync is running. The queued ciphertext is retrieved once.
        packet.issued_at_ms += 1;
        send(&b, &reply, Kind::PresenceSnapshot, &packet).await.unwrap();
        sync(&a).await;
        assert!(responses.try_recv().is_ok());
        assert!(responses.try_recv().is_err());
        metrics("reconnect").await;

        // Both devices can now decrypt. Compare a targeted reply with a batch.
        let me = a.user_id().unwrap();
        a.encryption().request_user_identity(me).await.unwrap();
        a.encryption()
            .get_device(me, other.device_id().unwrap())
            .await
            .unwrap()
            .unwrap()
            .verify()
            .await
            .unwrap();
        b.encryption().request_user_identity(me).await.unwrap();
        other.encryption().request_user_identity(b.user_id().unwrap()).await.unwrap();
        let both = devices(&b, me, false).await.unwrap();
        assert_eq!(both.len(), 2);
        // Simulate the SDK's failed-recipient list against the two real devices.
        let failed = both.iter().map(|d| (me.to_owned(), d.device_id().to_owned())).collect::<Vec<_>>();
        let partial = addressed(&both, &failed[..1]).unwrap();
        assert_eq!(partial.len(), 1);
        assert!(partial[0].matches(&both[1]));
        assert!(!partial[0].matches(&both[0]));
        assert_eq!(addressed(&both, &failed), Err(FailureKind::ServerUnavailable));
        metrics("").await;
        packet.issued_at_ms += 1;
        send(&b, &reply, Kind::PresenceSnapshot, &packet).await.unwrap();
        sync(&a).await;
        assert!(sync(&other).await.to_device.is_empty());
        assert!(responses.try_recv().is_ok());
        metrics("targeted").await;
        let ordinary = both.iter().find(|device| device.device_id() == other.device_id().unwrap()).unwrap();
        send(&b, std::slice::from_ref(ordinary), Kind::PresenceRequest, &request(crate::rooms::now_ms()))
            .await
            .unwrap();
        let ignored = sync(&other).await;
        assert_eq!(ignored.to_device.len(), 1);
        assert!(ignored.rooms.iter_all_room_ids().next().is_none());
        assert!(ignored.notifications.is_empty());
        assert!(other.joined_rooms().is_empty());
        assert!(sync(&b).await.to_device.is_empty());
        metrics("standard SDK ignores a request").await;
        let mut excluded = listen(&other, sharing);
        let sent = send(&b, &both, Kind::PresenceRequest, &request(crate::rooms::now_ms())).await.unwrap();
        assert_eq!(sent.len(), both.len());
        sync(&a).await;
        sync(&other).await;
        assert!(responses.try_recv().is_ok());
        assert!(excluded.try_recv().is_ok());
        metrics("two signed devices").await;
    });
}
