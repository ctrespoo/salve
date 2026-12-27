//! Defeitos achados usando o aplicativo. Rode com `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

mod support;

use salve_api::*;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    time::Duration,
};
use support::{Device, PASSWORD, Raw, data_dir, register, request, say, see, server, step};

/// Nomes únicos por execução: o Synapse é compartilhado e guarda o que já foi criado.
fn unique(name: &str) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let tag = std::time::UNIX_EPOCH.elapsed().expect("relógio").as_secs() % 10_000_000;
    format!("{name}{tag}x{}", NEXT.fetch_add(1, Ordering::SeqCst))
}

fn community(name: &str, with_default_channels: bool) -> Command {
    Command::CreateCommunity { name: name.into(), avatar: None, with_default_channels }
}

fn channel_names(device: &Device, community: &RoomId) -> Vec<String> {
    let community = device.state.community(community);
    let categories = community.into_iter().flat_map(|community| community.categories.iter());
    categories.flat_map(|category| category.channels.iter()).map(|c| c.name.to_string()).collect()
}

fn pause(seconds: u64) {
    std::thread::sleep(Duration::from_secs(seconds));
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn community_with_default_channels() {
    let name = unique("dona");
    let (mut ana, _) = register("ana", &name);

    step("comunidade com canais iniciais");
    let command = community("Clube", true);
    let club = ana.room(command);
    ana.wait("três canais", |state| {
        let community = state.community(&club)?;
        let channels: usize = community.categories.iter().map(|c| c.channels.len()).sum();
        (channels == 3).then_some(())
    });
    ana.wait("salas dos canais", |state| (state.rooms.len() == 3).then_some(()));
    pause(2);
    ana.wait("nada", |_| Some(()));
    let rooms: Vec<_> =
        ana.state.rooms.iter().map(|room| (room.name.to_string(), room.kind.clone())).collect();
    assert_eq!(rooms.len(), 3, "sala sobrando: {rooms:?}");
    let raw = Raw::login(&name);
    assert_eq!(raw.get("/joined_rooms")["joined_rooms"].as_array().map(Vec::len), Some(4));
}

/// Repassa tudo ao Synapse e recusa o enésimo `createRoom`.
fn failing_proxy(upstream: String, fail: u32) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("porta livre");
    let address = format!("localhost:{}", listener.local_addr().expect("porta").port());
    let creations = Arc::new(AtomicU32::new(0));
    std::thread::spawn(move || {
        for client in listener.incoming().flatten() {
            let (upstream, creations) = (upstream.clone(), Arc::clone(&creations));
            std::thread::spawn(move || forward(client, &upstream, &creations, fail));
        }
    });
    address
}

fn forward(mut client: TcpStream, upstream: &str, creations: &AtomicU32, fail: u32) -> Option<()> {
    let mut reader = BufReader::new(client.try_clone().ok()?);
    let mut head = String::new();
    let mut length = 0;
    let mut first = true;
    let mut create = false;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(value) = lower.strip_prefix("content-length:") {
            length = value.trim().parse().ok()?;
        }
        create |= first && line.contains("/createRoom");
        // A descoberta apontaria o cliente direto para o Synapse, por fora do repasse.
        if first && line.contains("/.well-known/") {
            let response = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            return client.write_all(response.as_bytes()).ok();
        }
        first = false;
        if !lower.starts_with("connection:") {
            head.push_str(&line);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    // O login devolve o endereço do Synapse, por onde o cliente passaria por fora.
    let login = head.contains("/login");
    if create && creations.fetch_add(1, Ordering::SeqCst) + 1 == fail {
        let error = r#"{"errcode":"M_FORBIDDEN","error":"falha de teste"}"#;
        let response = format!(
            "HTTP/1.1 403 Forbidden\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
             Connection: close\r\n\r\n{error}",
            error.len()
        );
        return client.write_all(response.as_bytes()).ok();
    }
    let mut server = TcpStream::connect(upstream).ok()?;
    server.write_all(format!("{head}Connection: close\r\n\r\n").as_bytes()).ok()?;
    server.write_all(&body).ok()?;
    if !login {
        return std::io::copy(&mut server, &mut client).ok().map(|_| ());
    }
    let mut response = Vec::new();
    server.read_to_end(&mut response).ok()?;
    let text = String::from_utf8_lossy(&response).replace("\"well_known\"", "\"ignored___\"");
    client.write_all(text.as_bytes()).ok()
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn a_channel_that_fails_is_reported_and_leaves_no_nameless_room() {
    let name = unique("falha");
    let upstream = server().replace("localhost", "127.0.0.1");
    let proxy = failing_proxy(upstream, 4);
    let mut ana = Device::start("ana", &data_dir("ana"));
    ana.ok(Command::Register {
        server: proxy.into(),
        user: name.clone().into(),
        password: Secret::new(PASSWORD),
        token: None,
    });
    ana.signed_in();
    ana.online();

    let command = community("Meio", true);
    // Os canais são criados juntos: o recusado é o que chegar por último.
    let outcome = ana.ok(command);
    let Outcome::Community { id: club, missing } = outcome else { panic!("{outcome:?}") };
    assert_eq!(missing.len(), 1, "{missing:?}");
    pause(3);
    ana.wait("nada", |_| Some(()));
    assert_eq!(channel_names(&ana, &club).len(), 2);
    assert!(ana.state.rooms.iter().all(|room| !room.name.is_empty()), "{:?}", ana.state.rooms);
    let raw = Raw::login(&name);
    assert_eq!(raw.get("/joined_rooms")["joined_rooms"].as_array().map(Vec::len), Some(3));
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn who_accepts_sees_the_members_and_the_channel_names() {
    let (ana_name, rui_name) = (unique("ana"), unique("rui"));
    let (mut ana, ana_account) = register("ana", &ana_name);
    let (mut rui, rui_account) = register("rui", &rui_name);
    let both = [ana_account.user_id, rui_account.user_id.clone()];

    step("grupo");
    let group = ana.room(Command::CreateGroup {
        name: "Pedal".into(),
        avatar: None,
        invite: vec![rui_account.user_id.clone()],
    });
    rui.wait("convite", |state| state.room(&group).map(|_| ()));
    // A lista aberta durante o convite não pode ficar valendo depois de aceitar.
    rui.ok(Command::WatchMembers(group.clone()));
    rui.ok(Command::UnwatchMembers(group.clone()));
    rui.ok(Command::Join(group.clone()));
    rui.ok(Command::OpenTimeline(group.clone()));
    rui.ok(Command::WatchMembers(group.clone()));
    pause(5);
    rui.wait("membros", |state| state.members.contains_key(&group).then_some(()));
    let listed: Vec<_> = rui.state.members[&group].iter().map(|m| (m.person.id.clone(), m.state)).collect();
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert!(both.iter().all(|id| listed.contains(&(id.clone(), MemberState::Joined))), "{listed:?}");

    step("comunidade");
    let command = community("Bairro", true);
    let club = ana.room(command);
    ana.wait("canais", |state| (state.rooms.len() == 4).then_some(()));
    ana.ok(Command::Invite { room: club.clone(), users: vec![rui_account.user_id] });
    rui.wait("convite", |state| state.community(&club).map(|_| ()));
    rui.ok(Command::Join(club.clone()));
    rui.wait("canais na lista", |state| (state.rooms.len() == 4).then_some(()));
    let check = |device: &Device| {
        let names = channel_names(device, &club);
        assert_eq!(names.len(), 3, "{names:?}");
        assert!(names.iter().all(|name| !name.is_empty()), "{names:?}");
        let rooms: Vec<_> = device.state.rooms.iter().map(|r| (r.name.clone(), r.kind.clone())).collect();
        assert!(rooms.iter().all(|(name, _)| !name.is_empty() && &**name != "Empty Room"), "{rooms:?}");
    };
    check(&rui);
    pause(5);
    rui.wait("nada", |_| Some(()));
    check(&rui);
}

fn complete(device: &mut Device, room: &RoomId, what: &str) {
    device.ok(Command::OpenTimeline(room.clone()));
    pause(2);
    device.wait("linha do tempo", |state| state.timelines.get(room).map(|_| ()));
    if device.state.timelines[room].history != History::Complete {
        device.ok(Command::LoadOlder(room.clone()));
    }
    device.wait(&format!("início de {what}"), |state| {
        (state.timelines[room].history == History::Complete).then_some(())
    });
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn short_conversations_reach_their_start() {
    let (ana_name, rui_name) = (unique("ana"), unique("rui"));
    let (mut ana, _) = register("ana", &ana_name);
    let (mut rui, rui_account) = register("rui", &rui_name);

    step("grupo novo");
    let group = ana.room(Command::CreateGroup { name: "Novo".into(), avatar: None, invite: vec![] });
    complete(&mut ana, &group, "grupo novo");

    step("conversa privada com poucas mensagens");
    let direct = ana.room(Command::StartDirect(rui_account.user_id));
    rui.wait("convite", |state| state.room(&direct).map(|_| ()));
    rui.ok(Command::Join(direct.clone()));
    ana.ok(Command::OpenTimeline(direct.clone()));
    for text in ["um", "dois", "três"] {
        say(&mut ana, &direct, text);
    }
    see(&mut ana, &direct, "três");
    complete(&mut ana, &direct, "conversa");
    complete(&mut rui, &direct, "conversa de quem entrou");

    step("canal novo");
    let command = community("Praça", true);
    let club = ana.room(command);
    let general = ana.wait("canal", |state| state.channel(&club, "geral").map(|c| c.id.clone()));
    complete(&mut ana, &general, "canal novo");

    step("histórico longo: cada pedido traz mais até o começo");
    let raw = Raw::login(&ana_name);
    let long = RoomId::new(
        request("POST", "/createRoom", &raw.token, &json!({ "name": "Longa" }))["room_id"].as_str().unwrap(),
    );
    let mut raw = raw;
    for number in 0..120 {
        raw.text(&long, &format!("m{number}"));
    }
    let mut late = Device::start("late", &data_dir("late"));
    late.ok(Command::SignInWithPassword {
        server: server(),
        user: ana_name.as_str().into(),
        password: Secret::new(PASSWORD),
    });
    late.signed_in();
    late.online();
    late.wait("sala", |state| state.room(&long).map(|_| ()));
    late.ok(Command::OpenTimeline(long.clone()));
    pause(3);
    for _ in 0..8 {
        late.wait("linha do tempo", |state| state.timelines.get(&long).map(|_| ()));
        if late.state.timelines[&long].history == History::Complete {
            break;
        }
        let before = late.state.messages(&long).count();
        late.ok(Command::LoadOlder(long.clone()));
        late.wait("mais mensagens ou o começo", |state| {
            let grew = state.messages(&long).count() > before;
            (grew || state.timelines[&long].history == History::Complete).then_some(())
        });
    }
    late.wait("começo", |state| {
        (state.timelines[&long].history == History::Complete && state.messages(&long).count() == 120)
            .then_some(())
    });
}

fn png() -> Upload {
    let picture = image::RgbImage::from_pixel(32, 32, image::Rgb([10, 120, 200]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut bytes, image::ImageFormat::Png).expect("PNG em memória");
    Upload { file_name: "foto.png".into(), mime: "image/png".into(), bytes: bytes.into_inner().into() }
}

fn now_ms() -> i64 {
    i64::try_from(std::time::UNIX_EPOCH.elapsed().expect("relógio").as_millis()).expect("hora")
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn the_list_orders_by_activity_and_shows_previews() {
    let ana_name = unique("ana");
    let (mut ana, _) = register("ana", &ana_name);
    let mut raw = Raw::login(&ana_name);
    let token = raw.token.clone();
    let create = |name: &str| {
        let response = request("POST", "/createRoom", &token, &json!({ "name": name }));
        RoomId::new(response["room_id"].as_str().expect("sala"))
    };

    step("conversa com muitas mensagens e eventos sem prévia no fim");
    let busy = create("Café das seis");
    for number in 0..60 {
        raw.text(&busy, &format!("m{number}"));
    }
    for number in 0..25 {
        let path = format!("/rooms/{}/state/m.room.topic", busy.as_str());
        request("PUT", &path, &raw.token, &json!({ "topic": format!("assunto {number}") }));
    }

    step("grupo novo vai para o topo, com a hora da criação");
    pause(1);
    let before = now_ms() - 30_000;
    let group = ana.room(Command::CreateGroup { name: "Pedal".into(), avatar: Some(png()), invite: vec![] });
    let ordered = |state: &support::State| {
        let room = state.room(&group)?;
        room.avatar.as_ref()?;
        (state.rooms.first()?.id == group && room.active_ms >= before).then_some(())
    };
    ana.wait("grupo com foto no topo", ordered);

    step("primeiro login em outro aparelho");
    let mut late = Device::start("late", &data_dir("late"));
    late.ok(Command::SignInWithPassword {
        server: server(),
        user: ana_name.as_str().into(),
        password: Secret::new(PASSWORD),
    });
    late.signed_in();
    late.online();
    late.wait("grupo no topo e prévia na outra", |state| {
        ordered(state)?;
        let preview = state.room(&busy)?.latest.as_ref()?;
        (preview.content == PreviewContent::Text("m59".into())).then_some(())
    });
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn formatted_messages_arrive_as_markdown() {
    let (ana_name, rui_name) = (unique("ana"), unique("rui"));
    let (mut ana, ana_account) = register("ana", &ana_name);
    ana.ok(Command::SetDisplayName("Ana Lima".into()));
    let (mut rui, rui_account) = register("rui", &rui_name);
    let group = ana.room(Command::CreateGroup {
        name: "Fotos".into(),
        avatar: None,
        invite: vec![rui_account.user_id],
    });
    rui.wait("convite", |state| state.room(&group).map(|_| ()));
    rui.ok(Command::Join(group.clone()));
    rui.ok(Command::OpenTimeline(group.clone()));
    ana.ok(Command::OpenTimeline(group.clone()));

    step("texto do próprio Salve volta como foi escrito");
    let typed = "**negrito** e 2 * 3\n\n- um\n- dois";
    say(&mut ana, &group, typed);
    see(&mut rui, &group, typed);

    step("HTML de ponte");
    // Sala cifrada aceita evento em claro pela API: é o que interessa conferir aqui.
    let mut raw = Raw::login(&ana_name);
    let user = ana_account.user_id.as_str();
    let html = format!(
        "<mx-reply><blockquote>citada</blockquote></mx-reply><p>Lista 🎉</p><ul><li>pão</li><li>café</li></ul>\
         <pre><code>let a = 1;\n</code></pre><blockquote><p>disse ela</p></blockquote>\
         <p><a href=\"https://matrix.to/#/{user}\">{user}</a> ok</p>"
    );
    raw.message(
        &group,
        json!({
            "msgtype": "m.text", "body": format!("Lista {user}"),
            "format": "org.matrix.custom.html", "formatted_body": html,
            "m.mentions": { "user_ids": [user] },
        }),
    );
    let markdown = "Lista 🎉\n\n- pão\n- café\n\n```\nlet a = 1;\n```\n\n> disse ela\n\n@Ana Lima ok";
    let message = see(&mut rui, &group, markdown);
    assert_eq!(&*message.mentions[0].name, "Ana Lima");
    rui.wait("prévia sem marcação", |state| {
        let preview = state.room(&group)?.latest.as_ref()?;
        let PreviewContent::Text(text) = &preview.content else { return None };
        (text.contains("Lista 🎉")
            && text.contains("• pão")
            && text.contains("@Ana Lima")
            && !text.contains('`'))
        .then_some(())
    });
}

/// Um toque como o Salve e o Element Call mandam: participação, aviso novo e aviso antigo.
struct Ringer {
    raw: Raw,
    room: RoomId,
    sent: u32,
}

impl Ringer {
    fn send(&mut self, kind: &str, content: &Value) -> String {
        self.sent += 1;
        let path = format!("/rooms/{}/send/{kind}/{}{}", self.room.as_str(), now_ms(), self.sent);
        request("PUT", &path, &self.raw.token, content)["event_id"].as_str().expect("evento").to_owned()
    }

    fn member(raw: &Raw, room: &RoomId, joined: bool) -> String {
        let key = format!("_{}_TESTE_m.call", raw.user);
        let path = format!("/rooms/{}/state/org.matrix.msc3401.call.member/{key}", room.as_str());
        let content = if joined {
            json!({ "application": "m.call", "call_id": "", "device_id": "TESTE", "expires": 60_000,
                    "focus_active": { "type": "livekit", "focus_selection": "multi_sfu" },
                    "foci_preferred": [] })
        } else {
            json!({})
        };
        request("PUT", &path, &raw.token, &content)["event_id"].as_str().expect("estado").to_owned()
    }

    fn ring(&mut self, lifetime: u64) -> String {
        let membership = Self::member(&self.raw, &self.room, true);
        let notification = self.send(
            "org.matrix.msc4075.rtc.notification",
            &json!({ "notification_type": "ring", "sender_ts": now_ms(), "lifetime": lifetime,
                     "m.mentions": { "room": true }, "m.call.intent": "audio",
                     "m.relates_to": { "rel_type": "m.reference", "event_id": membership } }),
        );
        self.send(
            "org.matrix.msc4075.call.notify",
            &json!({ "application": "m.call", "call_id": "", "notify_type": "ring",
                     "m.mentions": { "room": true } }),
        );
        notification
    }

    fn hang_up(&self) {
        Self::member(&self.raw, &self.room, false);
    }
}

fn expect_calls(device: &mut Device, room: &RoomId, expected: &[CallOutcome]) {
    device.wait(&format!("chamadas {expected:?}"), |state| {
        let items = state.timelines.get(room)?.items.iter();
        let found: Vec<CallOutcome> = items
            .filter_map(|item| match item {
                TimelineItem::Notice { notice: Notice::Call(outcome), .. } => Some(*outcome),
                _ => None,
            })
            .collect();
        (found == expected).then_some(())
    });
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn unanswered_calls_are_missed_or_declined() {
    use CallOutcome::{Declined, Missed, Started};
    let (ana_name, rui_name) = (unique("ana"), unique("rui"));
    let (mut rui, rui_account) = register("rui", &rui_name);
    let (_ana, _) = register("ana", &ana_name);
    let raw = Raw::login(&ana_name);
    let response = request(
        "POST",
        "/createRoom",
        &raw.token,
        &json!({ "name": "Toques", "preset": "trusted_private_chat", "invite": [rui_account.user_id.as_str()] }),
    );
    let room = RoomId::new(response["room_id"].as_str().expect("sala"));
    rui.wait("convite", |state| state.room(&room).map(|_| ()));
    rui.ok(Command::Join(room.clone()));
    let rui_raw = Raw::login(&rui_name);
    let mut ana = Ringer { raw, room: room.clone(), sent: 0 };

    step("tocou e ninguém atendeu, com a conversa fechada");
    ana.ring(4_000);
    pause(6);
    ana.hang_up();
    rui.wait("menção da perdida", |state| state.room(&room).filter(|r| r.mentions > 0).map(|_| ()));
    pause(2);
    rui.wait("nada", |_| Some(()));
    rui.ok(Command::OpenTimeline(room.clone()));
    expect_calls(&mut rui, &room, &[Missed]);
    rui.ok(Command::MarkRead(room.clone()));
    rui.wait("contador zerado", |state| {
        state.room(&room).filter(|r| r.mentions == 0 && r.unread == 0).map(|_| ())
    });
    pause(5);
    rui.wait("nada", |_| Some(()));
    assert_eq!(rui.state.room(&room).map(|r| r.mentions), Some(0), "o contador não volta");

    step("com a conversa aberta, passa de tocando a perdida sozinha");
    ana.ring(5_000);
    expect_calls(&mut rui, &room, &[Missed, Started]);
    expect_calls(&mut rui, &room, &[Missed, Missed]);
    ana.hang_up();

    step("quem ligou desistiu antes");
    ana.ring(30_000);
    expect_calls(&mut rui, &room, &[Missed, Missed, Started]);
    ana.hang_up();
    expect_calls(&mut rui, &room, &[Missed, Missed, Missed]);

    step("recusada");
    let notification = ana.ring(30_000);
    let decline = json!({ "m.relates_to": { "rel_type": "m.reference", "event_id": notification } });
    let mut callee = Ringer { raw: rui_raw, room: room.clone(), sent: 100 };
    callee.send("org.matrix.msc4310.rtc.decline", &decline);
    expect_calls(&mut rui, &room, &[Missed, Missed, Missed, Declined]);
    ana.hang_up();

    step("atendida");
    ana.ring(4_000);
    Ringer::member(&callee.raw, &room, true);
    ana.hang_up();
    callee.hang_up();
    pause(6);
    expect_calls(&mut rui, &room, &[Missed, Missed, Missed, Declined, Started]);
}

/// Aceita e confere que, na resposta, a sala já não é convite no que a interface recebeu.
fn accept(device: &mut Device, room: &RoomId) {
    device.ok(Command::Join(room.clone()));
    let membership = device.state.room(room).map(|room| &room.membership);
    let community = device.state.community(room).map(|community| &community.membership);
    assert_eq!(membership.or(community), Some(&Membership::Joined), "a resposta veio antes das listas");
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn accepted_invites_arrive_complete() {
    let (mut ana, _) = register("ana", &unique("ana"));
    let (mut rui, rui_account) = register("rui", &unique("rui"));

    step("conversa direta com mensagem: a prévia vem junto");
    let direct = ana.room(Command::StartDirect(rui_account.user_id.clone()));
    ana.wait("conversa", |state| state.room(&direct).map(|_| ()));
    ana.ok(Command::OpenTimeline(direct.clone()));
    say(&mut ana, &direct, "oi, tudo bem?");
    see(&mut ana, &direct, "oi, tudo bem?");
    rui.wait("convite", |state| state.room(&direct).map(|_| ()));
    accept(&mut rui, &direct);
    let preview = rui.wait("prévia", |state| state.room(&direct)?.latest.clone());
    assert_eq!(preview.content, PreviewContent::Text("oi, tudo bem?".into()));

    step("comunidade: segue como convite até ter os canais");
    let club = ana.room(community("Clube", true));
    ana.wait("canais", |state| (state.rooms.len() == 4).then_some(()));
    ana.ok(Command::Invite { room: club.clone(), users: vec![rui_account.user_id] });
    rui.wait("convite", |state| state.community(&club).map(|_| ()));
    let before = rui.state.community_history.len();
    accept(&mut rui, &club);
    for communities in &rui.state.community_history[before..] {
        let club = communities.iter().find(|community| community.id == club);
        let club = club.expect("a comunidade não some no caminho");
        let channels = club.categories.iter().flat_map(|category| category.channels.iter());
        if club.membership == Membership::Joined {
            let joined = channels.filter(|channel| channel.access == ChannelAccess::Joined).count();
            assert_eq!(joined, 3, "{club:?}");
        }
    }
    assert_eq!(rui.state.rooms.len(), 4, "os canais já estão na lista");
    rui.assert_one_reply_each();
}
