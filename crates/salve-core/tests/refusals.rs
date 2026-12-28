//! Simulate refused, delayed and interrupted requests for reactions, edits, deletions, forwards, messages,
//! community creation and missed calls. A local proxy controls failures. Set `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

#[path = "support/proxy.rs"]
mod proxy;
mod support;

use proxy::Proxy;
use salve_api::*;
use std::time::{Duration, Instant};
use support::{Device, PASSWORD, Raw, data_dir, register, say, server, step};

const SLOW: Duration = Duration::from_secs(3);

struct Account {
    proxy: Proxy,
    device: Device,
    user: String,
    dir: support::DataDir,
}

fn account(tag: &'static str) -> Account {
    let proxy = Proxy::start(server().to_string());
    let stamp = std::time::UNIX_EPOCH.elapsed().expect("clock").as_millis();
    let user = format!("{tag}{stamp}");
    let dir = data_dir(tag);
    let mut device = Device::start(tag, &dir);
    device.ok(Command::Register {
        server: proxy.address.as_str().into(),
        user: user.as_str().into(),
        password: Secret::new(PASSWORD),
        token: None,
    });
    device.signed_in();
    device.online();
    Account { proxy, device, user, dir }
}

fn group(device: &mut Device, invite: Vec<UserId>) -> RoomId {
    let room = device.room(Command::CreateGroup { name: "Falhas".into(), avatar: None, invite });
    device.wait("group", |state| state.room(&room).map(|_| ()));
    device.ok(Command::OpenTimeline(room.clone()));
    room
}

fn react(room: &RoomId, message: &Message, key: &str) -> Command {
    Command::ToggleReaction { room: room.clone(), message: message.id.clone(), key: key.into() }
}

fn edit(room: &RoomId, message: &Message, text: &str) -> Command {
    Command::EditMessage {
        room: room.clone(),
        message: message.id.clone(),
        text: text.into(),
        mentions: Default::default(),
    }
}

fn delete(room: &RoomId, message: &Message) -> Command {
    Command::DeleteMessage { room: room.clone(), message: message.id.clone(), reason: None }
}

fn send(room: &RoomId, text: &str) -> Command {
    let mentions = Mentions::default();
    Command::SendText { room: room.clone(), text: text.into(), mentions, reply_to: None }
}

/// Find the message with this identifier once it satisfies the predicate.
fn when(
    device: &mut Device,
    room: &RoomId,
    id: &MessageId,
    what: &str,
    ready: impl Fn(&Message) -> bool,
) -> Message {
    device
        .wait(what, |state| state.messages(room).find(|message| message.id == *id && ready(message)).cloned())
}

fn body(message: &Message) -> &str {
    match &message.body {
        Body::Text(text) => text,
        other => panic!("expected text, got {other:?}"),
    }
}

fn sent(device: &mut Device, room: &RoomId, text: &str) -> Message {
    device.wait(&format!("{text:?} sent"), |state| {
        state.text(room, text).filter(|message| {
            message.event.is_some() && matches!(message.delivery, Delivery::Sent | Delivery::Read { .. })
        })
    })
}

fn say_sent(device: &mut Device, room: &RoomId, text: &str) -> Message {
    say(device, room, text);
    sent(device, room, text)
}

/// Check that the request is still pending after a short delay.
fn still_waiting(device: &mut Device, request: RequestId) {
    std::thread::sleep(Duration::from_millis(1200));
    device.wait("events", |_| Some(()));
    assert!(!device.finished(request), "request completed before the provider responded");
}

#[test]
#[ignore = "requires infra/dev"]
fn reactions_wait_for_the_provider_and_never_block_the_room() {
    let Account { proxy, mut device, .. } = account("reagir");
    let room = group(&mut device, Vec::new());
    let message = say_sent(&mut device, &room, "alvo");

    step("rejected reaction disappears, request fails and queue advances");
    proxy.fail("/send/m.reaction", 403);
    let failure = device.call(react(&room, &message, "👍")).expect_err("403");
    assert_eq!(failure.kind, FailureKind::PermissionDenied, "{failure}");
    when(&mut device, &room, &message.id, "reaction undone", |m| m.reactions.is_empty());
    proxy.clear();
    say_sent(&mut device, &room, "depois da recusa");

    step("delayed reaction stays pending until the response");
    proxy.delay("/send/m.reaction", SLOW);
    let request = device.send(react(&room, &message, "❤"));
    let pending =
        when(&mut device, &room, &message.id, "pending reaction", |m| m.reactions.iter().any(|r| r.pending));
    assert_eq!(&*pending.reactions[0].key, "❤️");
    still_waiting(&mut device, request);
    device.result(request).expect("accepted");
    when(&mut device, &room, &message.id, "confirmed reaction", |m| {
        m.reactions.iter().any(|r| r.mine && !r.pending)
    });
    proxy.clear();

    step("reaction remains on rejected removal");
    proxy.fail("/redact/", 403);
    device.call(react(&room, &message, "❤️")).expect_err("403");
    when(&mut device, &room, &message.id, "reaction restored", |m| {
        m.reactions.iter().any(|r| r.mine && !r.pending)
    });
    proxy.clear();

    step("delayed removal stays pending and then clears");
    proxy.delay("/redact/", SLOW);
    let request = device.send(react(&room, &message, "❤"));
    when(&mut device, &room, &message.id, "pending removal", |m| {
        m.reactions.iter().any(|r| r.mine && r.pending)
    });
    still_waiting(&mut device, request);
    device.result(request).expect("accepted");
    when(&mut device, &room, &message.id, "removed reaction", |m| m.reactions.is_empty());
    proxy.clear();

    step("an equivalent reaction spelling from another client merges with ours");
    let user = device.signed_in().user_id;
    let mut other = Raw::login(user.as_str());
    let event = message.event.clone().expect("event");
    other.reaction(&room, &event, "❤");
    when(&mut device, &room, &message.id, "heart reaction from another client", |m| {
        m.reactions.len() == 1 && &*m.reactions[0].key == "❤️" && m.reactions[0].mine
    });
    device.ok(react(&room, &message, "❤️"));
    when(&mut device, &room, &message.id, "removed heart reaction", |m| m.reactions.is_empty());
    device.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn edits_and_deletions_show_what_the_provider_has_not_accepted() {
    let Account { proxy, mut device, .. } = account("apagar");
    let room = group(&mut device, Vec::new());
    let message = say_sent(&mut device, &room, "original");

    step("restore the message on rejected deletion");
    proxy.fail_after("/redact/", 403, SLOW);
    let request = device.send(delete(&room, &message));
    let deleting = when(&mut device, &room, &message.id, "apagando", |m| m.change == Some(Change::Deleting));
    assert_eq!(body(&deleting), "original");
    still_waiting(&mut device, request);
    let failure = device.result(request).expect_err("403");
    assert_eq!(failure.kind, FailureKind::PermissionDenied, "{failure}");
    let back = when(&mut device, &room, &message.id, "restored message", |m| m.change.is_none());
    assert_eq!(body(&back), "original");
    proxy.clear();

    step("restore original on rejected edit");
    proxy.fail_after("/send/", 403, SLOW);
    let request = device.send(edit(&room, &message, "recusado"));
    when(&mut device, &room, &message.id, "editando", |m| {
        m.change == Some(Change::Editing) && body(m) == "recusado"
    });
    still_waiting(&mut device, request);
    device.result(request).expect_err("403");
    when(&mut device, &room, &message.id, "texto antigo", |m| {
        m.change.is_none() && body(m) == "original" && !m.edited
    });
    proxy.clear();

    step("delayed edit acceptance");
    proxy.delay("/send/", SLOW);
    let request = device.send(edit(&room, &message, "editado"));
    when(&mut device, &room, &message.id, "editando", |m| m.change == Some(Change::Editing));
    still_waiting(&mut device, request);
    device.result(request).expect("accepted");
    when(&mut device, &room, &message.id, "editada", |m| m.change.is_none() && m.edited);
    proxy.clear();

    step("provider accepts the deletion after a delay");
    proxy.delay("/redact/", SLOW);
    let request = device.send(delete(&room, &message));
    let deleting = when(&mut device, &room, &message.id, "apagando", |m| m.change == Some(Change::Deleting));
    assert_eq!(body(&deleting), "editado");
    still_waiting(&mut device, request);
    device.result(request).expect("accepted");
    when(&mut device, &room, &message.id, "apagada", |m| m.body == Body::Deleted && m.change.is_none());
    proxy.clear();
    device.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn refused_and_failing_messages_stay_visible() {
    let Account { proxy, mut device, .. } = account("texto");
    let room = group(&mut device, Vec::new());
    let target = group(&mut device, Vec::new());
    let original = say_sent(&mut device, &room, "para encaminhar");
    let forward = Command::Forward {
        from: room.clone(),
        messages: vec![original.id.clone()],
        to: vec![target.clone()],
    };

    step("forwarding waits for the provider");
    proxy.delay("/send/", SLOW);
    let request = device.send(forward.clone());
    still_waiting(&mut device, request);
    device.result(request).expect("accepted");
    proxy.clear();

    step("rejected forward leaves no message in the destination");
    proxy.fail("/send/", 403);
    let failure = device.call(forward).expect_err("403");
    assert_eq!(failure.kind, FailureKind::PermissionDenied, "{failure}");
    device.wait("one forwarded message", |state| (state.messages(&target).count() == 1).then_some(()));
    proxy.clear();

    step("a rejected message does not obscure the following one");
    proxy.fail("/send/", 403);
    device.ok(send(&room, "primeira"));
    let failed = |m: &Message| matches!(m.delivery, Delivery::Failed(_));
    let first = device.wait("failure", |state| state.text(&room, "primeira").filter(failed));
    device.ok(send(&room, "segunda"));
    device.wait("blocked with a notification", |state| state.text(&room, "segunda").filter(failed));
    let preview = device.wait("pending preview", |state| state.room(&room)?.latest.clone());
    assert!(preview.pending, "{preview:?}");
    let stuck = device.call(react(&room, &original, "👍")).expect_err("previously rejected message");
    assert_eq!(stuck.kind, FailureKind::Unexpected);
    proxy.clear();

    step("retry immediately restores Sending");
    proxy.delay("/send/", SLOW);
    let second = device.wait("second", |state| state.text(&room, "segunda"));
    device.ok(Command::RetrySend { room: room.clone(), message: second.id.clone() });
    let sending = |m: &Message| matches!(m.delivery, Delivery::Sending { .. });
    when(&mut device, &room, &first.id, "first message sending", sending);
    when(&mut device, &room, &second.id, "second message sending", sending);
    proxy.clear();
    sent(&mut device, &room, "primeira");
    sent(&mut device, &room, "segunda");
    device.wait("accepted preview", |state| (!state.room(&room)?.latest.as_ref()?.pending).then_some(()));

    step("HTTP 500 is distinct from a network error");
    proxy.fail("/send/", 500);
    device.ok(send(&room, "com o servidor mal"));
    let broken = device.wait("server unavailable", |state| {
        state.text(&room, "com o servidor mal").filter(|m| {
            matches!(&m.delivery, Delivery::Failed(failure) if failure.kind == FailureKind::ServerUnavailable)
        })
    });
    device.wait("pending preview", |state| state.room(&room)?.latest.as_ref()?.pending.then_some(()));
    proxy.clear();
    device.ok(Command::RetrySend { room: room.clone(), message: broken.id });
    sent(&mut device, &room, "com o servidor mal");

    step("other requests distinguish server and network failures too");
    proxy.fail("/user_directory/search", 502);
    let failure = device.call(Command::FindPeople { query: "ana".into() }).expect_err("502");
    assert_eq!(failure.kind, FailureKind::ServerUnavailable, "{failure}");
    proxy.clear();
    device.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn pending_changes_survive_a_restart() {
    let Account { proxy, mut device, dir, .. } = account("reabrir");
    let room = group(&mut device, Vec::new());
    let edited = say_sent(&mut device, &room, "vai mudar");
    let deleted = say_sent(&mut device, &room, "vai sumir");
    let liked = say_sent(&mut device, &room, "curtida");
    let loved = say_sent(&mut device, &room, "amada");
    device.ok(react(&room, &loved, "🎉"));

    proxy.cut(true);
    device.wait("disconnected", |state| (state.connection == Some(Connection::Offline)).then_some(()));
    let waiting = [
        device.send(edit(&room, &edited, "mudou")),
        device.send(delete(&room, &deleted)),
        device.send(react(&room, &liked, "👍")),
        device.send(react(&room, &loved, "🎉")),
    ];
    device.ok(send(&room, "in the dark"));
    std::thread::sleep(Duration::from_secs(2));
    device.wait("events", |_| Some(()));
    assert!(waiting.iter().all(|request| !device.finished(*request)), "requests wait offline");
    drop(device);
    std::thread::sleep(Duration::from_secs(2));

    step("pending remains pending after reopening offline");
    let mut device = Device::start("reabrir", &dir);
    device.signed_in();
    device.wait("room", |state| state.room(&room).map(|_| ()));
    device.ok(Command::OpenTimeline(room.clone()));
    let is = |message: &Message, original: &Message| message.event == original.event;
    device.wait("pending edit", |state| {
        state
            .messages(&room)
            .find(|m| is(m, &edited))
            .filter(|m| m.change == Some(Change::Editing) && body(m) == "mudou")
            .map(|_| ())
    });
    device.wait("pending deletion retains text", |state| {
        state
            .messages(&room)
            .find(|m| is(m, &deleted))
            .filter(|m| m.change == Some(Change::Deleting) && body(m) == "vai sumir")
            .map(|_| ())
    });
    device.wait("pending reaction", |state| {
        let message = state.messages(&room).find(|m| is(m, &liked))?;
        message.reactions.iter().any(|r| r.mine && r.pending).then_some(())
    });
    device.wait("pending removal", |state| {
        let message = state.messages(&room).find(|m| is(m, &loved))?;
        message.reactions.iter().any(|r| r.mine && r.pending).then_some(())
    });
    device.wait("pending preview", |state| state.room(&room)?.latest.as_ref()?.pending.then_some(()));

    step("queue accepted after reconnect");
    proxy.cut(false);
    sent(&mut device, &room, "in the dark");
    device.wait("accepted requests", |state| {
        let find = |original| state.messages(&room).find(|m| is(m, original));
        let done = find(&edited)?.change.is_none()
            && find(&deleted)?.body == Body::Deleted
            && find(&liked)?.reactions.iter().all(|r| !r.pending)
            && find(&loved)?.reactions.is_empty();
        done.then_some(())
    });
    device.assert_one_reply_each();
}

/// All requests have completed successfully.
fn accepted(device: &mut Device, requests: &[RequestId]) {
    for request in requests {
        device.result(*request).expect("accepted");
    }
}

#[test]
#[ignore = "requires infra/dev"]
fn quick_repetitions_keep_the_last_intention() {
    let Account { proxy, mut device, .. } = account("repetir");
    let (mut peer, account) = register("observer", &format!("observer{}", unique_stamp()));
    let room = group(&mut device, vec![account.user_id.clone()]);
    peer.wait("invitation", |s| s.room(&room).map(|_| ()));
    peer.ok(Command::Join(room.clone()));
    peer.ok(Command::OpenTimeline(room.clone()));
    let observer = Raw::login(account.user_id.as_str());
    let message = say_sent(&mut device, &room, "target");
    let event = message.event.as_ref().expect("sent event");
    support::see(&mut peer, &room, "target");
    let mut check = |device: &mut Device, marker: &str, expected: Option<&str>| {
        // A cancelled send may still reach the server before its dependent
        // redaction. Wait for later traffic in the same queue and the peer's
        // sync instead of sampling either timeline after a fixed sleep.
        say_sent(device, &room, marker);
        support::see(&mut peer, &room, marker);
        for client in [device, &mut peer] {
            client.wait("final reaction after queue drained", |state| {
                let item = state.messages(&room).find(|m| m.event.as_ref() == Some(event))?;
                let ready = match (expected, &*item.reactions) {
                    (None, []) => true,
                    (Some(key), [reaction]) => {
                        !reaction.pending && reaction.key.as_ref() == key && reaction.people.len() == 1
                    }
                    _ => false,
                };
                ready.then_some(())
            });
        }
        // A timeline can merge duplicate annotations from one sender.
        let response = observer.get_v1(&format!("/rooms/{room}/relations/{event}/m.annotation/m.reaction"));
        let chunk = response["chunk"].as_array().expect("relations");
        assert_eq!(chunk.len(), usize::from(expected.is_some()), "unexpected active reactions on the server");
        if let Some(key) = expected {
            assert_eq!(chunk[0]["content"]["m.relates_to"]["key"], key);
        }
    };

    step("two consecutive clicks cancel the reaction");
    proxy.delay("/send/", SLOW);
    let both = [device.send(react(&room, &message, "👍")), device.send(react(&room, &message, "👍"))];
    accepted(&mut device, &both);
    proxy.clear();
    check(&mut device, "after cancellation", None);

    step("restore a reaction while removal is in flight");
    device.ok(react(&room, &message, "🎉"));
    when(&mut device, &room, &message.id, "reagiu", |m| m.reactions.iter().any(|r| r.mine && !r.pending));
    proxy.delay("/redact/", SLOW);
    let off = device.send(react(&room, &message, "🎉"));
    std::thread::sleep(Duration::from_secs(1));
    let on = device.send(react(&room, &message, "🎉"));
    accepted(&mut device, &[off, on]);
    proxy.clear();
    check(&mut device, "after restoration", Some("🎉"));

    step("two edits to an unsent message");
    proxy.cut(true);
    device.wait("disconnected", |state| (state.connection == Some(Connection::Offline)).then_some(()));
    device.ok(send(&room, "rascunho"));
    let draft = device.wait("queued", |state| state.text(&room, "rascunho"));
    let first = device.send(edit(&room, &draft, "segundo texto"));
    let draft = device.wait("first edit", |state| state.text(&room, "segundo texto"));
    let second = device.send(edit(&room, &draft, "terceiro texto"));
    device.wait("second edit", |state| state.text(&room, "terceiro texto").map(|_| ()));
    assert!(!device.finished(first), "the first edit completed before the provider responded");
    proxy.cut(false);
    accepted(&mut device, &[first, second]);
    sent(&mut device, &room, "terceiro texto");
    device.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn a_failing_destination_does_not_leave_the_others_behind() {
    let Account { proxy, mut device, .. } = account("destinos");
    let room = group(&mut device, Vec::new());
    let target = group(&mut device, Vec::new());
    let original = say_sent(&mut device, &room, "para encaminhar");

    proxy.fail_after("/send/", 403, SLOW);
    let to = vec![target.clone(), RoomId::new("!nada:localhost")];
    let request = device.send(Command::Forward { from: room.clone(), messages: vec![original.id], to });
    device.result(request).expect_err("all destinations rejected the forward");
    std::thread::sleep(Duration::from_secs(1));
    device.wait("no message in destination", |state| (state.messages(&target).count() == 0).then_some(()));
    proxy.clear();
    device.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn a_provider_error_never_leaves_the_queue_stuck_in_silence() {
    let Account { proxy, mut device, .. } = account("erro500");
    let room = group(&mut device, Vec::new());
    let message = say_sent(&mut device, &room, "alvo");
    let unavailable = |m: &Message| matches!(&m.delivery, Delivery::Failed(failure) if failure.kind == FailureKind::ServerUnavailable);

    step("a message with HTTP 500 remains failed during retries, then sends automatically");
    proxy.fail_after("/send/", 500, SLOW);
    device.ok(send(&room, "insiste"));
    let failed = device.wait("failure", |state| state.text(&room, "insiste").filter(unavailable));
    let until = Instant::now() + Duration::from_secs(12);
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(200));
        let shown =
            device.wait("message", |state| state.messages(&room).find(|m| m.id == failed.id).cloned());
        assert!(unavailable(&shown), "{:?}", shown.delivery);
    }
    proxy.clear();
    sent(&mut device, &room, "insiste");

    for (label, path, command) in [
        ("reaction", "/send/m.reaction", react(&room, &message, "👍")),
        ("edit", "/send/m.room.encrypted", edit(&room, &message, "mudou")),
        ("deletion", "/redact/", delete(&room, &message)),
    ] {
        step(&format!("{label} with HTTP 500 stops, reports the cause and advances the queue"));
        proxy.fail(path, 500);
        let request = device.send(command);
        std::thread::sleep(Duration::from_millis(300));
        let behind = format!("following {label}");
        // Edits and new messages use the same encrypted event endpoint. The second request must wait for
        // the first.
        device.ok(send(&room, &behind));
        let failure = device.result(request).expect_err("500");
        assert_eq!(failure.kind, FailureKind::ServerUnavailable, "{failure}");
        if label == "edit" {
            proxy.clear();
        }
        sent(&mut device, &room, &behind);
        proxy.clear();
    }
    let unchanged = when(&mut device, &room, &message.id, "desfeito", |m| m.change.is_none());
    assert_eq!(body(&unchanged), "alvo");
    assert!(unchanged.reactions.is_empty(), "{unchanged:?}");
    device.assert_one_reply_each();
}

#[test]
#[ignore = "requires infra/dev"]
fn a_refused_message_does_not_hide_newer_ones() {
    let Account { proxy, mut device, .. } = account("previa");
    let (mut other, other_account) = register("bia", &format!("bia{}", unique_stamp()));
    let room = group(&mut device, vec![other_account.user_id]);
    other.wait("invitation", |state| state.room(&room).map(|_| ()));
    other.ok(Command::Join(room.clone()));
    other.ok(Command::OpenTimeline(room.clone()));

    proxy.fail("/send/", 403);
    device.ok(send(&room, "recusada"));
    device.wait("preview of the rejected message", |state| {
        let delivery = state.text(&room, "recusada")?.delivery;
        let latest = state.room(&room)?.latest.as_ref()?;
        (matches!(delivery, Delivery::Failed(_)) && latest.mine && latest.pending).then_some(())
    });

    let sent = say_sent(&mut other, &room, "newest");
    // The encrypted event can arrive before its key. Require both the
    // decrypted timeline and the matching inbox preview to catch up.
    let received = support::see(&mut device, &room, "newest");
    assert_eq!(received.event, sent.event);
    let preview = device.wait("decrypted preview from the other account", |state| {
        let latest = state.room(&room)?.latest.as_ref()?;
        (latest.event == sent.event && latest.content != PreviewContent::Undecryptable)
            .then(|| latest.clone())
    });
    assert!(!preview.pending && !preview.mine);
    assert_eq!(preview.content, PreviewContent::Text("newest".into()));
}

fn unique_stamp() -> u128 {
    std::time::UNIX_EPOCH.elapsed().expect("clock").as_millis()
}
