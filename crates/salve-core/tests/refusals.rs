//! O que o provedor recusa, demora a aceitar ou não recebe: reações, edições, exclusões,
//! encaminhamentos, mensagens, criação de comunidade e chamadas perdidas. Um repassador próprio
//! força as falhas. Rode com `SALVE_E2E=localhost:18008`.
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
    dir: std::path::PathBuf,
}

fn account(tag: &'static str) -> Account {
    let proxy = Proxy::start(server().to_string());
    let stamp = std::time::UNIX_EPOCH.elapsed().expect("relógio").as_millis();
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
    device.wait("grupo", |state| state.room(&room).map(|_| ()));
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

/// A mensagem com este identificador, quando cumprir a condição.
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
        other => panic!("esperava texto, veio {other:?}"),
    }
}

fn sent(device: &mut Device, room: &RoomId, text: &str) -> Message {
    device.wait(&format!("{text:?} enviada"), |state| {
        state.text(room, text).filter(|message| {
            message.event.is_some() && matches!(message.delivery, Delivery::Sent | Delivery::Read { .. })
        })
    })
}

fn say_sent(device: &mut Device, room: &RoomId, text: &str) -> Message {
    say(device, room, text);
    sent(device, room, text)
}

/// Sem resposta ainda, passado um instante.
fn still_waiting(device: &mut Device, request: RequestId) {
    std::thread::sleep(Duration::from_millis(1200));
    device.wait("eventos", |_| Some(()));
    assert!(!device.finished(request), "o pedido terminou antes de o provedor responder");
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn reactions_wait_for_the_provider_and_never_block_the_room() {
    let Account { proxy, mut device, .. } = account("reagir");
    let room = group(&mut device, Vec::new());
    let message = say_sent(&mut device, &room, "alvo");

    step("reação recusada: some, o pedido falha e a fila anda");
    proxy.fail("/send/m.reaction", 403);
    let failure = device.call(react(&room, &message, "👍")).expect_err("403");
    assert_eq!(failure.kind, FailureKind::PermissionDenied, "{failure}");
    when(&mut device, &room, &message.id, "reação desfeita", |m| m.reactions.is_empty());
    proxy.clear();
    say_sent(&mut device, &room, "depois da recusa");

    step("reação demorada: pendente até a resposta");
    proxy.delay("/send/m.reaction", SLOW);
    let request = device.send(react(&room, &message, "❤"));
    let pending =
        when(&mut device, &room, &message.id, "reação pendente", |m| m.reactions.iter().any(|r| r.pending));
    assert_eq!(&*pending.reactions[0].key, "❤️");
    still_waiting(&mut device, request);
    device.result(request).expect("aceita");
    when(&mut device, &room, &message.id, "reação confirmada", |m| {
        m.reactions.iter().any(|r| r.mine && !r.pending)
    });
    proxy.clear();

    step("retirada recusada: a reação fica");
    proxy.fail("/redact/", 403);
    device.call(react(&room, &message, "❤️")).expect_err("403");
    when(&mut device, &room, &message.id, "reação de volta", |m| {
        m.reactions.iter().any(|r| r.mine && !r.pending)
    });
    proxy.clear();

    step("retirada demorada: pendente e depois some");
    proxy.delay("/redact/", SLOW);
    let request = device.send(react(&room, &message, "❤"));
    when(&mut device, &room, &message.id, "retirada pendente", |m| {
        m.reactions.iter().any(|r| r.mine && r.pending)
    });
    still_waiting(&mut device, request);
    device.result(request).expect("aceita");
    when(&mut device, &room, &message.id, "reação retirada", |m| m.reactions.is_empty());
    proxy.clear();

    step("a grafia de outro cliente se junta à nossa");
    let user = device.signed_in().user_id;
    let mut other = Raw::login(user.as_str());
    let event = message.event.clone().expect("evento");
    other.reaction(&room, &event, "❤");
    when(&mut device, &room, &message.id, "coração do outro cliente", |m| {
        m.reactions.len() == 1 && &*m.reactions[0].key == "❤️" && m.reactions[0].mine
    });
    device.ok(react(&room, &message, "❤️"));
    when(&mut device, &room, &message.id, "coração retirado", |m| m.reactions.is_empty());
    device.assert_one_reply_each();
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn edits_and_deletions_show_what_the_provider_has_not_accepted() {
    let Account { proxy, mut device, .. } = account("apagar");
    let room = group(&mut device, Vec::new());
    let message = say_sent(&mut device, &room, "original");

    step("apagar recusado: a mensagem volta");
    proxy.fail_after("/redact/", 403, SLOW);
    let request = device.send(delete(&room, &message));
    let deleting = when(&mut device, &room, &message.id, "apagando", |m| m.change == Some(Change::Deleting));
    assert_eq!(body(&deleting), "original");
    still_waiting(&mut device, request);
    let failure = device.result(request).expect_err("403");
    assert_eq!(failure.kind, FailureKind::PermissionDenied, "{failure}");
    let back = when(&mut device, &room, &message.id, "mensagem de volta", |m| m.change.is_none());
    assert_eq!(body(&back), "original");
    proxy.clear();

    step("edição recusada: o texto antigo volta");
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

    step("edição aceita depois de um tempo");
    proxy.delay("/send/", SLOW);
    let request = device.send(edit(&room, &message, "editado"));
    when(&mut device, &room, &message.id, "editando", |m| m.change == Some(Change::Editing));
    still_waiting(&mut device, request);
    device.result(request).expect("aceita");
    when(&mut device, &room, &message.id, "editada", |m| m.change.is_none() && m.edited);
    proxy.clear();

    step("apagar aceito depois de um tempo");
    proxy.delay("/redact/", SLOW);
    let request = device.send(delete(&room, &message));
    let deleting = when(&mut device, &room, &message.id, "apagando", |m| m.change == Some(Change::Deleting));
    assert_eq!(body(&deleting), "editado");
    still_waiting(&mut device, request);
    device.result(request).expect("aceita");
    when(&mut device, &room, &message.id, "apagada", |m| m.body == Body::Deleted && m.change.is_none());
    proxy.clear();
    device.assert_one_reply_each();
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn refused_and_failing_messages_stay_visible() {
    let Account { proxy, mut device, .. } = account("texto");
    let room = group(&mut device, Vec::new());
    let target = group(&mut device, Vec::new());
    let original = say_sent(&mut device, &room, "para encaminhar");
    let forward =
        Command::Forward { from: room.clone(), message: original.id.clone(), to: vec![target.clone()] };

    step("encaminhar espera o provedor");
    proxy.delay("/send/", SLOW);
    let request = device.send(forward.clone());
    still_waiting(&mut device, request);
    device.result(request).expect("aceito");
    proxy.clear();

    step("encaminhamento recusado não fica no destino");
    proxy.fail("/send/", 403);
    let failure = device.call(forward).expect_err("403");
    assert_eq!(failure.kind, FailureKind::PermissionDenied, "{failure}");
    device.wait("um só encaminhado", |state| (state.messages(&target).count() == 1).then_some(()));
    proxy.clear();

    step("recusada: falha, e a seguinte não fica calada");
    proxy.fail("/send/", 403);
    device.ok(send(&room, "primeira"));
    let failed = |m: &Message| matches!(m.delivery, Delivery::Failed(_));
    let first = device.wait("falha", |state| state.text(&room, "primeira").filter(failed));
    device.ok(send(&room, "segunda"));
    device.wait("presa e avisada", |state| state.text(&room, "segunda").filter(failed));
    let preview = device.wait("prévia pendente", |state| state.room(&room)?.latest.clone());
    assert!(preview.pending, "{preview:?}");
    let stuck = device.call(react(&room, &original, "👍")).expect_err("há uma recusada na frente");
    assert_eq!(stuck.kind, FailureKind::Unexpected);
    proxy.clear();

    step("tentar de novo volta para Enviando na hora");
    proxy.delay("/send/", SLOW);
    let second = device.wait("segunda", |state| state.text(&room, "segunda"));
    device.ok(Command::RetrySend { room: room.clone(), message: second.id.clone() });
    let sending = |m: &Message| matches!(m.delivery, Delivery::Sending { .. });
    when(&mut device, &room, &first.id, "primeira enviando", sending);
    when(&mut device, &room, &second.id, "segunda enviando", sending);
    proxy.clear();
    sent(&mut device, &room, "primeira");
    sent(&mut device, &room, "segunda");
    device.wait("prévia aceita", |state| (!state.room(&room)?.latest.as_ref()?.pending).then_some(()));

    step("500 não é falta de internet");
    proxy.fail("/send/", 500);
    device.ok(send(&room, "com o servidor mal"));
    let broken = device.wait("servidor indisponível", |state| {
        state.text(&room, "com o servidor mal").filter(|m| {
            matches!(&m.delivery, Delivery::Failed(failure) if failure.kind == FailureKind::ServerUnavailable)
        })
    });
    device.wait("prévia pendente", |state| state.room(&room)?.latest.as_ref()?.pending.then_some(()));
    proxy.clear();
    device.ok(Command::RetrySend { room: room.clone(), message: broken.id });
    sent(&mut device, &room, "com o servidor mal");

    step("os outros pedidos também separam servidor e rede");
    proxy.fail("/user_directory/search", 502);
    let failure = device.call(Command::FindPeople { query: "ana".into() }).expect_err("502");
    assert_eq!(failure.kind, FailureKind::ServerUnavailable, "{failure}");
    proxy.clear();
    device.assert_one_reply_each();
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn pending_changes_survive_a_restart() {
    let Account { proxy, mut device, dir, .. } = account("reabrir");
    let room = group(&mut device, Vec::new());
    let edited = say_sent(&mut device, &room, "vai mudar");
    let deleted = say_sent(&mut device, &room, "vai sumir");
    let liked = say_sent(&mut device, &room, "curtida");
    let loved = say_sent(&mut device, &room, "amada");
    device.ok(react(&room, &loved, "🎉"));

    proxy.cut(true);
    device.wait("sem conexão", |state| (state.connection == Some(Connection::Offline)).then_some(()));
    let waiting = [
        device.send(edit(&room, &edited, "mudou")),
        device.send(delete(&room, &deleted)),
        device.send(react(&room, &liked, "👍")),
        device.send(react(&room, &loved, "🎉")),
    ];
    device.ok(send(&room, "no escuro"));
    std::thread::sleep(Duration::from_secs(2));
    device.wait("eventos", |_| Some(()));
    assert!(waiting.iter().all(|request| !device.finished(*request)), "sem rede os pedidos esperam");
    drop(device);
    std::thread::sleep(Duration::from_secs(2));

    step("reaberto sem rede: o pendente continua pendente");
    let mut device = Device::start("reabrir", &dir);
    device.signed_in();
    device.wait("sala", |state| state.room(&room).map(|_| ()));
    device.ok(Command::OpenTimeline(room.clone()));
    let is = |message: &Message, original: &Message| message.event == original.event;
    device.wait("edição pendente", |state| {
        state
            .messages(&room)
            .find(|m| is(m, &edited))
            .filter(|m| m.change == Some(Change::Editing) && body(m) == "mudou")
            .map(|_| ())
    });
    device.wait("exclusão pendente, com o texto", |state| {
        state
            .messages(&room)
            .find(|m| is(m, &deleted))
            .filter(|m| m.change == Some(Change::Deleting) && body(m) == "vai sumir")
            .map(|_| ())
    });
    device.wait("reação pendente", |state| {
        let message = state.messages(&room).find(|m| is(m, &liked))?;
        message.reactions.iter().any(|r| r.mine && r.pending).then_some(())
    });
    device.wait("retirada pendente", |state| {
        let message = state.messages(&room).find(|m| is(m, &loved))?;
        message.reactions.iter().any(|r| r.mine && r.pending).then_some(())
    });
    device.wait("prévia pendente", |state| state.room(&room)?.latest.as_ref()?.pending.then_some(()));

    step("com a rede de volta tudo é aceito");
    proxy.cut(false);
    sent(&mut device, &room, "no escuro");
    device.wait("aceitos", |state| {
        let find = |original| state.messages(&room).find(|m| is(m, original));
        let done = find(&edited)?.change.is_none()
            && find(&deleted)?.body == Body::Deleted
            && find(&liked)?.reactions.iter().all(|r| !r.pending)
            && find(&loved)?.reactions.is_empty();
        done.then_some(())
    });
    device.assert_one_reply_each();
}

/// Todos os pedidos terminados em sucesso.
fn accepted(device: &mut Device, requests: &[RequestId]) {
    for request in requests {
        device.result(*request).expect("aceito");
    }
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn quick_repetitions_keep_the_last_intention() {
    let Account { proxy, mut device, .. } = account("repetir");
    let room = group(&mut device, Vec::new());
    let message = say_sent(&mut device, &room, "alvo");
    let settle = |device: &mut Device| {
        std::thread::sleep(Duration::from_secs(8));
        device.wait("eventos", |_| Some(()));
    };
    let mine = |device: &Device| {
        let found = device.state.messages(&room).find(|m| m.id == message.id).expect("mensagem");
        found.reactions.iter().any(|r| r.mine)
    };

    step("dois toques seguidos: não sobra reação");
    proxy.delay("/send/", SLOW);
    let both = [device.send(react(&room, &message, "👍")), device.send(react(&room, &message, "👍"))];
    accepted(&mut device, &both);
    settle(&mut device);
    assert!(!mine(&device), "dois toques deixaram a reação");
    proxy.clear();

    step("repor enquanto a retirada ainda está a caminho");
    device.ok(react(&room, &message, "🎉"));
    when(&mut device, &room, &message.id, "reagiu", |m| m.reactions.iter().any(|r| r.mine && !r.pending));
    proxy.delay("/redact/", SLOW);
    let off = device.send(react(&room, &message, "🎉"));
    std::thread::sleep(Duration::from_secs(1));
    let on = device.send(react(&room, &message, "🎉"));
    accepted(&mut device, &[off, on]);
    settle(&mut device);
    assert!(mine(&device), "a reação reposta sumiu");
    proxy.clear();

    step("duas edições de uma mensagem que ainda não saiu");
    proxy.cut(true);
    device.wait("sem conexão", |state| (state.connection == Some(Connection::Offline)).then_some(()));
    device.ok(send(&room, "rascunho"));
    let draft = device.wait("na fila", |state| state.text(&room, "rascunho"));
    let first = device.send(edit(&room, &draft, "segundo texto"));
    let draft = device.wait("primeira edição", |state| state.text(&room, "segundo texto"));
    let second = device.send(edit(&room, &draft, "terceiro texto"));
    device.wait("segunda edição", |state| state.text(&room, "terceiro texto").map(|_| ()));
    assert!(!device.finished(first), "a primeira edição terminou sem o provedor responder");
    proxy.cut(false);
    accepted(&mut device, &[first, second]);
    sent(&mut device, &room, "terceiro texto");
    device.assert_one_reply_each();
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn a_failing_destination_does_not_leave_the_others_behind() {
    let Account { proxy, mut device, .. } = account("destinos");
    let room = group(&mut device, Vec::new());
    let target = group(&mut device, Vec::new());
    let original = say_sent(&mut device, &room, "para encaminhar");

    proxy.fail_after("/send/", 403, SLOW);
    let to = vec![target.clone(), RoomId::new("!nada:localhost")];
    let request = device.send(Command::Forward { from: room.clone(), message: original.id, to });
    device.result(request).expect_err("nenhum destino aceitou");
    std::thread::sleep(Duration::from_secs(1));
    device.wait("nada no destino", |state| (state.messages(&target).count() == 0).then_some(()));
    proxy.clear();
    device.assert_one_reply_each();
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn a_provider_error_never_leaves_the_queue_stuck_in_silence() {
    let Account { proxy, mut device, .. } = account("erro500");
    let room = group(&mut device, Vec::new());
    let message = say_sent(&mut device, &room, "alvo");
    let unavailable = |m: &Message| matches!(&m.delivery, Delivery::Failed(failure) if failure.kind == FailureKind::ServerUnavailable);

    step("mensagem com 500: a falha fica estável durante os reenvios, e sai sozinha");
    proxy.fail_after("/send/", 500, SLOW);
    device.ok(send(&room, "insiste"));
    let failed = device.wait("falha", |state| state.text(&room, "insiste").filter(unavailable));
    let until = Instant::now() + Duration::from_secs(12);
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(200));
        let shown =
            device.wait("mensagem", |state| state.messages(&room).find(|m| m.id == failed.id).cloned());
        assert!(unavailable(&shown), "{:?}", shown.delivery);
    }
    proxy.clear();
    sent(&mut device, &room, "insiste");

    for (label, path, command) in [
        ("reação", "/send/m.reaction", react(&room, &message, "👍")),
        ("edição", "/send/m.room.encrypted", edit(&room, &message, "mudou")),
        ("exclusão", "/redact/", delete(&room, &message)),
    ] {
        step(&format!("{label} com 500: desiste, diz por quê e a fila anda"));
        proxy.fail(path, 500);
        let request = device.send(command);
        std::thread::sleep(Duration::from_millis(300));
        let behind = format!("atrás da {label}");
        // Na sala cifrada a edição e o texto vão pelo mesmo caminho: o de trás só sai depois de liberar.
        device.ok(send(&room, &behind));
        let failure = device.result(request).expect_err("500");
        assert_eq!(failure.kind, FailureKind::ServerUnavailable, "{failure}");
        if label == "edição" {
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
#[ignore = "precisa do ambiente de infra/dev"]
fn a_refused_message_does_not_hide_newer_ones() {
    let Account { proxy, mut device, .. } = account("previa");
    let (mut other, other_account) = register("bia", &format!("bia{}", unique_stamp()));
    let room = group(&mut device, vec![other_account.user_id]);
    other.wait("convite", |state| state.room(&room).map(|_| ()));
    other.ok(Command::Join(room.clone()));
    other.ok(Command::OpenTimeline(room.clone()));

    proxy.fail("/send/", 403);
    device.ok(send(&room, "recusada"));
    device.wait("prévia da recusada", |state| state.room(&room)?.latest.as_ref()?.pending.then_some(()));
    std::thread::sleep(Duration::from_secs(1));
    say(&mut other, &room, "mais nova");
    let preview = device.wait("prévia da outra pessoa", |state| {
        state.room(&room)?.latest.clone().filter(|latest| !latest.mine)
    });
    assert_eq!(preview.content, PreviewContent::Text("mais nova".into()));
}

fn unique_stamp() -> u128 {
    std::time::UNIX_EPOCH.elapsed().expect("relógio").as_millis()
}
