//! End-to-end journey against `infra/dev`. Set `SALVE_E2E=localhost:18008`.
#![cfg(windows)]

mod support;

use salve_api::*;
use std::sync::Arc;
use support::{Device, data_dir};

const PASSWORD: &str = "Senha-de-teste-123";

fn server() -> Arc<str> {
    std::env::var("SALVE_E2E").expect("set SALVE_E2E=localhost:18008").into()
}

fn register(name: &'static str, user: &str, dir: &support::DataDir) -> Device {
    let mut device = Device::start(name, dir);
    device.ok(Command::Register {
        server: server(),
        user: user.into(),
        password: Secret::new(PASSWORD),
        token: None,
    });
    device.signed_in();
    device.online();
    device
}

fn say(device: &mut Device, room: &RoomId, text: &str) {
    device.ok(Command::SendText {
        room: room.clone(),
        text: text.into(),
        mentions: Mentions::default(),
        reply_to: None,
    });
}

fn shared(device: &mut Device, room: &RoomId, filter: SharedFilter) -> FoundMessages {
    let Outcome::Messages(page) = device.ok(Command::BrowseShared { room: room.clone(), filter, from: None })
    else {
        panic!("expected shared content")
    };
    page
}

fn open(device: &mut Device, room: &RoomId) {
    device.ok(Command::OpenTimeline(room.clone()));
}

fn see(device: &mut Device, room: &RoomId, text: &str) -> Message {
    device.wait(&format!("message {text:?}"), |state| state.text(room, text))
}

fn step(text: &str) {
    println!("== {text}");
}

fn png(width: u32, height: u32) -> Vec<u8> {
    let picture =
        image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 128]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut bytes, image::ImageFormat::Png).expect("in-memory PNG");
    bytes.into_inner()
}

#[test]
#[ignore = "requires infra/dev"]
fn community_messages_media_moderation_and_recovery() {
    let tag = std::time::UNIX_EPOCH.elapsed().expect("clock").as_secs() % 1_000_000;
    let (alice_name, bob_name, carol_name) =
        (format!("alice{tag}"), format!("bob{tag}"), format!("carol{tag}"));
    let alice_dir = data_dir("alice");

    step("discovery and registration");
    let mut probe = Device::start("probe", &data_dir("probe"));
    let Outcome::Provider(provider) = probe.ok(Command::DiscoverProvider { server: server() }) else {
        panic!("expected the provider")
    };
    assert!(provider.password, "{provider:?}");
    assert_eq!(provider.registration, Registration::Form { needs_token: false });
    let missing =
        probe.call(Command::DiscoverProvider { server: "localhost:1".into() }).expect_err("closed port");
    assert!(matches!(missing.kind, FailureKind::ProviderNotFound | FailureKind::Offline), "{missing}");

    let mut alice = register("alice", &alice_name, &alice_dir);
    let mut bob = register("bob", &bob_name, &data_dir("bob"));
    let mut carol = register("carol", &carol_name, &data_dir("carol"));
    let alice_id = alice.signed_in().user_id;
    let bob_id = bob.signed_in().user_id;
    let carol_id = carol.signed_in().user_id;

    let wrong = probe
        .call(Command::SignInWithPassword {
            server: server(),
            user: alice_name.as_str().into(),
            password: Secret::new("errada"),
        })
        .expect_err("incorrect password");
    assert_eq!(wrong.kind, FailureKind::WrongCredentials);
    let taken = probe
        .call(Command::Register {
            server: server(),
            user: alice_name.as_str().into(),
            password: Secret::new(PASSWORD),
            token: None,
        })
        .expect_err("name taken");
    assert_eq!(taken.kind, FailureKind::UserNameTaken);
    probe.assert_one_reply_each();

    step("calls without an engine");
    let room = RoomId::new("!x:y");
    let failure = alice
        .call(Command::JoinCall { room, ring: false, microphone: true, camera: false })
        .expect_err("no engine");
    assert_eq!(failure.kind, FailureKind::CallsUnavailable);

    step("community, categories and channels");
    let community = alice.room(Command::CreateCommunity {
        name: "Turma".into(),
        avatar: Some(Upload {
            file_name: "a.png".into(),
            mime: "image/png".into(),
            bytes: png(64, 64).into(),
        }),
        default_channels: Some(Default::default()),
    });
    let channels = ["geral", "avisos", "Sala de voz"];
    alice.wait("default channels", |state| {
        channels.iter().all(|name| state.channel(&community, name).is_some()).then_some(())
    });
    let general = alice.state.channel(&community, "geral").expect("general").id.clone();
    let announcements = alice.state.channel(&community, "avisos").expect("notifications").clone();
    assert_eq!(announcements.kind, ChannelKind::Announcements);
    let voice = alice.state.channel(&community, "Sala de voz").expect("voice").clone();
    assert_eq!(voice.kind, ChannelKind::Voice);
    let announcements = announcements.id;

    let category = alice.room(Command::CreateCategory { community: community.clone(), name: "Jogos".into() });
    let clips = alice.room(Command::CreateChannel {
        community: community.clone(),
        category: Some(category.clone()),
        name: "clipes".into(),
        kind: ChannelKind::Text,
        access: Access::Community,
    });
    let secret = alice.room(Command::CreateChannel {
        community: community.clone(),
        category: None,
        name: "moderação".into(),
        kind: ChannelKind::Text,
        access: Access::InviteOnly,
    });
    alice.wait("category and restricted channel", |state| {
        let found = state.community(&community)?;
        let jogos = found.categories.iter().find(|c| c.id.as_ref() == Some(&category))?;
        jogos.channels.iter().find(|c| c.id == clips)?;
        state.channel(&community, "moderação").filter(|c| c.restricted)?;
        (found.avatar.is_some() && found.permissions.manage_channels).then_some(())
    });
    let order: Vec<Arc<str>> = alice
        .state
        .community(&community)
        .expect("community")
        .categories
        .iter()
        .flat_map(|category| category.channels.iter().map(|channel| Arc::clone(&channel.name)))
        .collect();
    let order: Vec<&str> = order.iter().map(AsRef::as_ref).collect();
    assert_eq!(order, ["geral", "avisos", "Sala de voz", "moderação", "clipes"]);
    let avatar = alice.state.community(&community).and_then(|c| c.avatar.clone()).expect("avatar");
    let Outcome::Media(bytes) = alice.ok(Command::LoadMedia(avatar)) else { panic!("media") };
    assert!(!bytes.is_empty());

    step("invitation, joining and restricted access");
    alice.ok(Command::Invite { room: community.clone(), users: vec![bob_id.clone(), carol_id.clone()] });
    for device in [&mut bob, &mut carol] {
        device.wait("community invitation", |state| {
            state
                .community(&community)
                .filter(|c| matches!(c.membership, Membership::Invited { .. }))
                .map(|_| ())
        });
        device.ok(Command::Join(community.clone()));
        device.wait("public channels", |state| {
            ["geral", "avisos", "Sala de voz", "clipes"]
                .iter()
                .all(|name| {
                    state.channel(&community, name).is_some_and(|c| c.access == ChannelAccess::Joined)
                })
                .then_some(())
        });
    }
    assert!(
        bob.state.channel(&community, "moderação").is_none_or(|c| { c.access == ChannelAccess::NeedsInvite })
    );
    let denied = bob.call(Command::Join(secret)).expect_err("restricted channel");
    assert_eq!(denied.kind, FailureKind::PermissionDenied, "{denied}");

    step("messages, replies, reactions, edits and deletions");
    open(&mut alice, &general);
    open(&mut bob, &general);
    open(&mut carol, &general);
    say(&mut alice, &general, "salve, turma");
    let first = see(&mut bob, &general, "salve, turma");
    let notification = bob.wait("notification", |state| {
        state.notifications.iter().find(|n| n.content == PreviewContent::Text("salve, turma".into())).cloned()
    });
    assert_eq!(notification.room, general);
    bob.ok(Command::SendText {
        room: general.clone(),
        text: "salve!".into(),
        mentions: Default::default(),
        reply_to: first.event.clone(),
    });
    let reply = see(&mut alice, &general, "salve!");
    let quoted = reply.reply_to.expect("response");
    assert_eq!(quoted.preview, Some(PreviewContent::Text("salve, turma".into())));
    bob.ok(Command::ToggleReaction { room: general.clone(), message: first.id, key: "👍".into() });
    alice.wait("reaction", |state| {
        state
            .text(&general, "salve, turma")?
            .reactions
            .iter()
            .any(|r| &*r.key == "👍" && r.people.len() == 1 && !r.mine)
            .then_some(())
    });
    let mine = see(&mut alice, &general, "salve, turma");
    alice.ok(Command::EditMessage {
        room: general.clone(),
        message: mine.id.clone(),
        text: "salve, galera".into(),
        mentions: Mentions::default(),
    });
    let edited = see(&mut bob, &general, "salve, galera");
    assert!(edited.edited);
    alice.ok(Command::DeleteMessage { room: general.clone(), message: mine.id, reason: None });
    bob.wait("deletion", |state| state.messages(&general).any(|m| m.body == Body::Deleted).then_some(()));
    bob.ok(Command::MarkRead(general.clone()));
    bob.ok(Command::SetTyping { room: general.clone(), typing: true });
    alice.wait("typing", |state| state.typing.get(&general)?.iter().any(|p| p.id == bob_id).then_some(()));
    say(&mut alice, &general, "lido?");
    see(&mut bob, &general, "lido?");
    bob.ok(Command::MarkRead(general.clone()));
    alice.wait("read receipt", |state| {
        matches!(state.text(&general, "lido?")?.delivery, Delivery::Read { by } if by >= 1).then_some(())
    });

    step("announcement channel");
    open(&mut bob, &announcements);
    let permissions =
        bob.wait("permissions", |state| state.room(&announcements).map(|room| room.permissions));
    assert!(!permissions.send, "{permissions:?}");
    say(&mut bob, &announcements, "posso?");
    bob.wait("rejected send", |state| {
        matches!(state.text(&announcements, "posso?")?.delivery, Delivery::Failed(_)).then_some(())
    });
    let refused = bob.state.text(&announcements, "posso?").expect("echo");
    bob.ok(Command::DiscardFailed { room: announcements.clone(), message: refused.id });
    bob.wait("discarded", |state| state.text(&announcements, "posso?").is_none().then_some(()));

    step("media and voice");
    let original: Arc<[u8]> = png(1600, 1200).into();
    alice.ok(Command::SendFile {
        room: general.clone(),
        file: Upload { file_name: "foto.png".into(), mime: "image/png".into(), bytes: Arc::clone(&original) },
        caption: Some("olha isso".into()),
        reply_to: None,
    });
    let image = bob.wait("image", |state| {
        state.messages(&general).find_map(|m| match &m.body {
            Body::Image(media) => Some(media.clone()),
            _ => None,
        })
    });
    assert_eq!((image.width, image.height), (Some(1600), Some(1200)));
    assert_eq!(image.caption.as_deref(), Some("olha isso"));
    let gallery = shared(&mut bob, &general, SharedFilter::PhotosAndVideos);
    assert!(gallery.items.iter().any(|v| v.attachment.as_deref() == Some(&image)));
    let Outcome::Media(full) = bob.ok(Command::LoadMedia(image.id)) else { panic!("media") };
    assert_eq!(full, original);
    let thumbnail = image.thumbnail.expect("thumbnail");
    let Outcome::Media(small) = bob.ok(Command::LoadMedia(thumbnail)) else { panic!("media") };
    let small = image::load_from_memory(&small).expect("readable thumbnail");
    assert_eq!((small.width(), small.height()), (800, 600));
    alice.ok(Command::SendVoice {
        room: general.clone(),
        recording: Recording {
            audio: Upload {
                file_name: "voz.ogg".into(),
                mime: "audio/ogg".into(),
                bytes: vec![7; 4096].into(),
            },
            duration_ms: 2500,
            waveform: vec![0, 64, 128, 255].into(),
        },
        reply_to: None,
    });
    let (media, waveform) = bob.wait("voice", |state| {
        state.messages(&general).find_map(|m| match &m.body {
            Body::Voice { media, waveform } => Some((media.clone(), waveform.clone())),
            _ => None,
        })
    });
    assert_eq!(media.duration_ms, Some(2500));
    let recordings = shared(&mut bob, &general, SharedFilter::Voice);
    assert_eq!(recordings.items.len(), 1);
    assert_eq!(recordings.items[0].attachment.as_deref(), Some(&media));
    assert!(shared(&mut bob, &general, SharedFilter::Files).items.is_empty());
    assert_eq!(waveform.len(), 4, "{waveform:?}");
    assert!(waveform[0] == 0 && waveform[3] >= 250, "{waveform:?}");
    let too_big = alice
        .call(Command::SendFile {
            room: general.clone(),
            file: Upload {
                file_name: "grande.bin".into(),
                mime: "application/octet-stream".into(),
                bytes: vec![0; 11 << 20].into(),
            },
            caption: None,
            reply_to: None,
        })
        .expect_err("over the limit");
    assert!(matches!(too_big.kind, FailureKind::FileTooLarge { limit_bytes: Some(_) }), "{too_big}");

    step("encrypted direct chat and group");
    let direct = alice.room(Command::StartDirect(bob_id.clone()));
    bob.wait("direct invitation", |state| {
        state
            .room(&direct)
            .filter(|r| matches!(r.kind, RoomKind::Direct { .. }))
            .filter(|r| matches!(r.membership, Membership::Invited { .. }))
            .map(|_| ())
    });
    bob.ok(Command::Join(direct.clone()));
    bob.wait("joined chat", |state| {
        state
            .room(&direct)
            .filter(|r| r.membership == Membership::Joined)
            .filter(|r| r.encryption == Encryption::Encrypted)
            .filter(|r| matches!(&r.kind, RoomKind::Direct { with, .. } if with.id == alice_id))
            .map(|_| ())
    });
    alice.wait("Bob in the chat", |state| state.room(&direct).filter(|r| r.member_count == 2).map(|_| ()));
    open(&mut alice, &direct);
    open(&mut bob, &direct);
    say(&mut alice, &direct, "segredo entre nós");
    see(&mut bob, &direct, "segredo entre nós");
    say(&mut bob, &direct, "guardado");
    see(&mut alice, &direct, "guardado");
    assert_eq!(alice.room(Command::StartDirect(bob_id.clone())), direct, "reuse an existing chat");
    alice.ok(Command::SendFile {
        room: direct.clone(),
        file: Upload {
            file_name: "cifrado.txt".into(),
            mime: "text/plain".into(),
            bytes: b"conteudo cifrado".to_vec().into(),
        },
        caption: None,
        reply_to: None,
    });
    let file = bob.wait("encrypted file", |state| {
        state.messages(&direct).find_map(|m| match &m.body {
            Body::File(media) => Some(media.clone()),
            _ => None,
        })
    });
    let files = shared(&mut bob, &direct, SharedFilter::Files);
    assert_eq!(files.items.len(), 1);
    let saved = files.items[0].attachment.as_deref().unwrap();
    assert_eq!(*saved, file);
    let text = "map https://salve.test/location";
    say(&mut alice, &direct, text);
    see(&mut bob, &direct, text);
    let links = shared(&mut bob, &direct, SharedFilter::Links);
    assert_eq!(links.items.len(), 1);
    assert!(links.items[0].attachment.is_none());
    assert!(
        matches!(&links.items[0].content,PreviewContent::Text(t) if t.contains("https://salve.test/location"))
    );
    let Outcome::Media(plain) = bob.ok(Command::LoadMedia(saved.id.clone())) else { panic!("media") };
    assert_eq!(&*plain, b"conteudo cifrado");
    let group = alice.room(Command::CreateGroup {
        name: "Sexta".into(),
        avatar: None,
        invite: vec![bob_id.clone(), carol_id.clone()],
    });
    carol.wait("group invitation", |state| state.room(&group).map(|_| ()));
    carol.ok(Command::Join(group.clone()));
    carol.wait("encrypted group", |state| {
        state
            .room(&group)
            .filter(|r| r.encryption == Encryption::Encrypted && r.kind == RoomKind::Group)
            .map(|_| ())
    });
    let Outcome::People(people) = alice.ok(Command::FindPeople { query: bob_name.as_str().into() }) else {
        panic!("people")
    };
    assert!(people.iter().any(|p| p.id == bob_id), "{people:?}");
    let Outcome::Link(link) = alice.ok(Command::MakeInviteLink(community.clone())) else { panic!("link") };
    assert!(link.starts_with("https://matrix.to/#/"), "{link}");

    step("moderation");
    alice.ok(Command::WatchMembers(community.clone()));
    alice.wait("members", |state| state.members.get(&community).filter(|m| m.len() == 3).map(|_| ()));
    alice.ok(Command::SetRole { room: community.clone(), user: bob_id.clone(), role: Role::Moderator });
    alice.wait("role", |state| {
        state
            .members
            .get(&community)?
            .iter()
            .find(|m| m.person.id == bob_id)
            .filter(|m| m.role == Role::Moderator && m.can_moderate)
            .map(|_| ())
    });
    say(&mut carol, &general, "spam");
    let spam = see(&mut bob, &general, "spam");
    bob.wait("moderation power", |state| state.text(&general, "spam").filter(|m| m.can_delete).map(|_| ()));
    bob.ok(Command::DeleteMessage { room: general.clone(), message: spam.id, reason: Some("spam".into()) });
    carol.wait("removed by moderator", |state| state.text(&general, "spam").is_none().then_some(()));
    let denied = carol
        .call(Command::Kick { room: general.clone(), user: bob_id.clone(), reason: None })
        .expect_err("missing authority");
    assert_eq!(denied.kind, FailureKind::PermissionDenied, "{denied}");
    alice.ok(Command::Ban { room: community.clone(), user: carol_id.clone(), reason: None });
    carol.wait("banned from all rooms", |state| {
        (state.community(&community).is_none() && state.room(&general).is_none()).then_some(())
    });
    carol.call(Command::Join(community.clone())).expect_err("banned");
    alice.wait("ban list", |state| {
        state
            .members
            .get(&community)?
            .iter()
            .any(|m| m.person.id == carol_id && m.state == MemberState::Banned)
            .then_some(())
    });
    alice.ok(Command::Unban { room: community.clone(), user: carol_id });
    alice.ok(Command::UnwatchMembers(community.clone()));
    alice.ok(Command::SetNotifications { room: group.clone(), mode: NotifyMode::Muted });
    alice.wait("muted", |state| state.room(&group).filter(|r| r.notify == NotifyMode::Muted).map(|_| ()));
    bob.ok(Command::Leave(community.clone()));
    bob.wait("left", |state| state.community(&community).is_none().then_some(()));

    step("account");
    alice.ok(Command::SetDisplayName("Alice A.".into()));
    alice.wait("new name", |state| match &state.session {
        Some(SessionState::SignedIn(account)) if &*account.display_name == "Alice A." => Some(()),
        _ => None,
    });

    step("recovery on a second device");
    let Outcome::RecoveryKey(key) = alice.ok(Command::EnableRecovery) else { panic!("key") };
    alice.wait("recovery enabled", |state| {
        state.security.as_ref().filter(|s| s.recovery == RecoveryState::Enabled).map(|_| ())
    });
    let mut phone = Device::start("alice-2", &data_dir("alice2"));
    phone.ok(Command::SignInWithPassword {
        server: server(),
        user: alice_name.as_str().into(),
        password: Secret::new(PASSWORD),
    });
    phone.signed_in();
    phone.online();
    phone.wait("chat on new device", |state| state.room(&direct).map(|_| ()));
    let wrong =
        phone.call(Command::Recover { key: Secret::new("EsTc 1111 2222 3333") }).expect_err("incorrect key");
    assert_eq!(wrong.kind, FailureKind::WrongRecoveryKey, "{wrong}");
    phone.ok(Command::Recover { key });
    open(&mut phone, &direct);
    see(&mut phone, &direct, "segredo entre nós");

    step("emoji verification");
    // Recovery verified the new device. Use a third device to test SAS.
    let mut tablet = Device::start("alice-3", &data_dir("alice3"));
    tablet.ok(Command::SignInWithPassword {
        server: server(),
        user: alice_name.as_str().into(),
        password: Secret::new(PASSWORD),
    });
    tablet.signed_in();
    tablet.online();
    tablet.wait("devices", |state| state.security.as_ref().filter(|s| s.devices.len() >= 3).map(|_| ()));
    assert!(!tablet.state.security.as_ref().expect("security").this_device_verified);
    drop_verification(&mut phone);
    tablet.ok(Command::StartVerification { with: VerificationTarget::OwnDevices });
    let request = alice.wait("verification request", |state| {
        state.verification.clone().filter(|v| v.step == VerificationStep::Requested)
    });
    assert!(request.own_device);
    alice.ok(Command::AcceptVerification(request.id));
    let compare = |state: &support::State| match state.verification.as_ref()?.clone() {
        Verification { id, step: VerificationStep::Compare(code), .. } => Some((id, code)),
        _ => None,
    };
    let (here, mine) = tablet.wait("emoji", compare);
    let (there, theirs) = alice.wait("emoji", compare);
    assert_eq!(mine, theirs);
    tablet.ok(Command::ConfirmVerification { id: here.clone(), matches: true });
    alice.ok(Command::ConfirmVerification { id: there, matches: true });
    for device in [&mut tablet, &mut alice] {
        device.wait("verification complete", |state| {
            state.verification.as_ref().filter(|v| v.step == VerificationStep::Done).map(|_| ())
        });
    }
    tablet.wait("verified device", |state| {
        state.security.as_ref().filter(|s| s.this_device_verified).map(|_| ())
    });
    tablet.ok(Command::CancelVerification(here));
    tablet.wait("window closed", |state| state.verification.is_none().then_some(()));

    step("reopen without password and sign out");
    alice.assert_one_reply_each();
    drop(alice);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let mut alice = Device::start("alice (reaberta)", &alice_dir);
    assert_eq!(alice.signed_in().user_id, alice_id);
    alice.wait("restored rooms", |state| {
        (state.room(&direct).is_some() && state.community(&community).is_some()).then_some(())
    });
    open(&mut alice, &direct);
    see(&mut alice, &direct, "segredo entre nós");
    assert!(alice.state.notifications.is_empty(), "past events do not trigger notifications");

    step("server revoked the session");
    logout_everywhere(&alice_name);
    alice.wait("expired session", |state| match &state.session {
        Some(SessionState::SignedOut { reason: Some(reason) })
            if reason.kind == FailureKind::SessionExpired =>
        {
            Some(())
        }
        _ => None,
    });

    bob.ok(Command::SignOut);
    bob.wait("signed out", |state| {
        matches!(state.session, Some(SessionState::SignedOut { reason: None })).then_some(())
    });
    for device in [&mut alice, &mut bob, &mut carol, &mut phone, &mut tablet] {
        device.assert_one_reply_each();
    }
    step("done");
}

fn drop_verification(device: &mut Device) {
    device.state.verification = None;
}

fn curl(args: &[&str]) -> String {
    let output = std::process::Command::new("curl").args(args).output().expect("curl");
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn logout_everywhere(user: &str) {
    let base = format!("http://{}/_matrix/client/v3", server());
    let login = format!(
        r#"{{"type":"m.login.password","identifier":{{"type":"m.id.user","user":"{user}"}},"password":"{PASSWORD}"}}"#
    );
    let response = curl(&["-s", "-X", "POST", &format!("{base}/login"), "-d", &login]);
    let response: serde_json::Value = serde_json::from_str(&response).expect("login");
    let token = response["access_token"].as_str().expect("token");
    let header = format!("Authorization: Bearer {token}");
    curl(&["-s", "-X", "POST", &format!("{base}/logout/all"), "-H", &header, "-d", "{}"]);
}
