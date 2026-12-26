//! Busca, foco, fixadas, menções, presença, ajustes de conversa, encaminhamento e ignorados.
//! Rode com `SALVE_E2E=localhost:18008`.
#![cfg(windows)]
#![allow(dead_code)]

mod support;

use salve_api::*;
use serde_json::{Value, json};
use std::sync::Arc;
use support::{Device, data_dir};

const PASSWORD: &str = "Senha-de-teste-123";

fn server() -> Arc<str> {
    std::env::var("SALVE_E2E").expect("defina SALVE_E2E=localhost:18008").into()
}

fn register(name: &'static str, user: &str) -> (Device, Account) {
    let mut device = Device::start(name, &data_dir(name));
    device.ok(Command::Register {
        server: server(),
        user: user.into(),
        password: Secret::new(PASSWORD),
        token: None,
    });
    let account = device.signed_in();
    device.online();
    (device, account)
}

fn step(text: &str) {
    println!("== {text}");
}

fn say(device: &mut Device, room: &RoomId, text: &str) {
    let mentions = Mentions::default();
    device.ok(Command::SendText { room: room.clone(), text: text.into(), mentions, reply_to: None });
}

fn see(device: &mut Device, room: &RoomId, text: &str) -> Message {
    device.wait(&format!("mensagem {text:?}"), |state| {
        state.text(room, text).filter(|message| message.event.is_some())
    })
}

/// Outro cliente da mesma conta, falando direto com o servidor, como o Element faria.
struct Raw {
    token: String,
    user: String,
    sent: u32,
}

impl Raw {
    fn login(user: &str) -> Self {
        let body = json!({
            "type": "m.login.password",
            "identifier": { "type": "m.id.user", "user": user },
            "password": PASSWORD,
        });
        let response = request("POST", "/login", "", &body);
        let token = response["access_token"].as_str().expect("token").to_owned();
        let user = response["user_id"].as_str().expect("usuário").to_owned();
        Self { token, user, sent: 0 }
    }

    fn message(&mut self, room: &RoomId, content: Value) -> EventId {
        self.sent += 1;
        let stamp = std::time::UNIX_EPOCH.elapsed().expect("relógio").as_nanos();
        let path = format!("/rooms/{}/send/m.room.message/{stamp}{}", room.as_str(), self.sent);
        let response = request("PUT", &path, &self.token, &content);
        EventId::new(response["event_id"].as_str().expect("evento"))
    }

    fn text(&mut self, room: &RoomId, body: &str) -> EventId {
        self.message(room, json!({ "msgtype": "m.text", "body": body }))
    }

    fn get(&self, path: &str) -> Value {
        request("GET", path, &self.token, &Value::Null)
    }

    fn account_data(&self, room: &RoomId, kind: &str, content: &Value) {
        let path = format!("/user/{}/rooms/{}/account_data/{kind}", self.user, room.as_str());
        request("PUT", &path, &self.token, content);
    }
}

fn request(method: &str, path: &str, token: &str, body: &Value) -> Value {
    let url = format!("http://{}/_matrix/client/v3{}", server(), path.replace('#', "%23"));
    let mut command = std::process::Command::new("curl");
    command.args(["-s", "-X", method, &url, "-H", &format!("Authorization: Bearer {token}")]);
    if !body.is_null() {
        command.args(["-d", &body.to_string()]);
    }
    let output = command.output().expect("curl");
    serde_json::from_slice(&output.stdout).expect("JSON do servidor")
}

fn found(device: &mut Device, command: Command) -> FoundMessages {
    match device.ok(command) {
        Outcome::Messages(found) => found,
        other => panic!("esperava mensagens, veio {other:?}"),
    }
}

fn search(device: &mut Device, room: &RoomId, query: &str, from: Option<Arc<str>>) -> FoundMessages {
    found(device, Command::SearchMessages { room: room.clone(), query: query.into(), from })
}

fn texts(found: &FoundMessages) -> Vec<String> {
    found
        .items
        .iter()
        .map(|item| match &item.content {
            PreviewContent::Text(text) => text.to_string(),
            other => format!("{other:?}"),
        })
        .collect()
}

fn notices(device: &Device, room: &RoomId) -> Vec<Notice> {
    let timeline = device.state.timelines.get(room);
    let items = timeline.into_iter().flat_map(|timeline| timeline.items.iter());
    items
        .filter_map(|item| match item {
            TimelineItem::Notice { notice, .. } => Some(notice.clone()),
            _ => None,
        })
        .collect()
}

fn has_divider(device: &Device, room: &RoomId) -> bool {
    device.state.timelines[room].items.contains(&TimelineItem::NewMessages)
}

fn png(width: u32, height: u32) -> Upload {
    let picture =
        image::RgbImage::from_fn(width, height, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 7]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut bytes, image::ImageFormat::Png).expect("PNG em memória");
    Upload { file_name: "foto.png".into(), mime: "image/png".into(), bytes: bytes.into_inner().into() }
}

#[test]
#[ignore = "precisa do ambiente de infra/dev"]
fn search_focus_pins_mentions_presence_settings_forward_and_ignore() {
    let tag = std::time::UNIX_EPOCH.elapsed().expect("relógio").as_secs() % 1_000_000;
    let (ana_name, rui_name, bia_name) = (format!("ana{tag}c"), format!("rui{tag}c"), format!("bia{tag}c"));
    let (mut ana, ana_account) = register("ana", &ana_name);
    let (mut rui, rui_account) = register("rui", &rui_name);
    let (mut bia, bia_account) = register("bia", &bia_name);
    let ana_id = ana_account.user_id;
    let rui_id = rui_account.user_id;
    let bia_id = bia_account.user_id;
    let mut ana_raw = Raw::login(&ana_name);
    let rui_raw = Raw::login(&rui_name);

    step("presença");
    let direct = ana.room(Command::StartDirect(rui_id.clone()));
    rui.wait("convite", |state| state.room(&direct).map(|_| ()));
    rui.ok(Command::Join(direct.clone()));
    let online = |room: &Room| matches!(room.kind, RoomKind::Direct { presence: Presence::Online, .. });
    ana.wait("presença online", |state| state.room(&direct).filter(|room| online(room)).map(|_| ()));
    rui.wait("presença online", |state| state.room(&direct).filter(|room| online(room)).map(|_| ()));
    ana.ok(Command::WatchMembers(direct.clone()));
    ana.wait("presença do membro", |state| {
        let members = state.members.get(&direct)?;
        members.iter().all(|member| member.presence == Presence::Online).then_some(())
    });
    ana.ok(Command::UnwatchMembers(direct.clone()));

    step("sala aberta, permissões e ajustes");
    let community = ana.room(Command::CreateCommunity {
        name: "Praça".into(),
        avatar: None,
        with_default_channels: false,
    });
    ana.wait("comunidade", |state| {
        state.community(&community).filter(|c| c.access == Some(Access::InviteOnly)).map(|_| ())
    });
    let open = ana.room(Command::CreateChannel {
        community: community.clone(),
        category: None,
        name: "aberto".into(),
        kind: ChannelKind::Text,
        access: Access::Public,
    });
    let room = ana.wait("canal", |state| state.room(&open).filter(|room| room.permissions.pin).cloned());
    assert!(room.permissions.enable_encryption && room.permissions.mention_everyone);
    assert_eq!(room.access, Some(Access::Public));
    assert_eq!(room.history, Some(HistoryAccess::Everything));
    let link = match ana.ok(Command::MakeInviteLink(open.clone())) {
        Outcome::Link(link) => link,
        other => panic!("{other:?}"),
    };
    rui.room(Command::JoinByAddress(link.clone()));
    bia.room(Command::JoinByAddress(link));
    let guest = rui.wait("canal", |state| state.room(&open).cloned());
    assert!(!guest.permissions.pin && !guest.permissions.enable_encryption);
    assert!(!guest.permissions.mention_everyone);

    step("menções, reações e leitura");
    ana.ok(Command::OpenTimeline(open.clone()));
    rui.ok(Command::OpenTimeline(open.clone()));
    bia.ok(Command::OpenTimeline(open.clone()));
    let person = |id: &UserId, name: &str| Person { id: id.clone(), name: name.into(), avatar: None };
    let cite = format!("oi @{rui_name}, veja @sala");
    ana.ok(Command::SendText {
        room: open.clone(),
        text: cite.as_str().into(),
        mentions: Mentions { people: vec![person(&rui_id, &rui_name)], everyone: true },
        reply_to: None,
    });
    let seen = see(&mut rui, &open, &cite);
    assert!(seen.mentions_me);
    assert_eq!(seen.mentions.iter().map(|p| &p.id).collect::<Vec<_>>(), [&rui_id]);
    let for_bia = see(&mut bia, &open, &cite);
    assert!(for_bia.mentions_me, "@sala vale para todos");
    rui.wait("aviso com menção", |state| {
        state.notifications.iter().any(|n| n.room == open && n.mention).then_some(())
    });
    let event = seen.event.clone().expect("evento");
    let path = format!("/rooms/{}/event/{}", open.as_str(), event.as_str());
    let stored = ana_raw.get(&path);
    assert_eq!(stored["content"]["m.mentions"]["user_ids"], json!([rui_id.as_str()]), "{stored}");
    assert_eq!(stored["content"]["m.mentions"]["room"], json!(true));
    let html = stored["content"]["formatted_body"].as_str().expect("HTML");
    assert!(html.contains("https://matrix.to/#/@"), "{html}");

    // Como o Element escreve: só o nome no texto e a pessoa no link.
    let pill = format!("<a href=\"https://matrix.to/#/{}\">{rui_name}</a>: chegou", rui_id.as_str());
    ana_raw.message(
        &open,
        json!({
            "msgtype": "m.text",
            "body": format!("{rui_name}: chegou"),
            "format": "org.matrix.custom.html",
            "formatted_body": pill,
        }),
    );
    let element = see(&mut rui, &open, &format!("@{rui_name}: chegou"));
    assert!(element.mentions_me);
    assert_eq!(&*element.mentions[0].name, rui_name.as_str());

    rui.ok(Command::ToggleReaction { room: open.clone(), message: seen.id, key: "👍".into() });
    ana.wait("quem reagiu", |state| {
        let message = state.text(&open, &cite)?;
        let reaction = message.reactions.first()?;
        (&*reaction.people[0].name == rui_name.as_str() && !reaction.mine).then_some(())
    });
    say(&mut ana, &open, "quem leu?");
    see(&mut rui, &open, "quem leu?");
    rui.ok(Command::MarkRead(open.clone()));
    ana.wait("quem leu", |state| {
        let message = state.text(&open, "quem leu?")?;
        message.read_by.iter().any(|p| p.id == rui_id).then_some(())
    });

    step("divisor de novas e m.fully_read");
    rui.ok(Command::CloseTimeline(open.clone()));
    say(&mut ana, &open, "nova 1");
    say(&mut ana, &open, "nova 2");
    rui.wait("não lidas", |state| state.room(&open).filter(|r| r.unread >= 2).map(|_| ()));
    rui.ok(Command::OpenTimeline(open.clone()));
    let last = see(&mut rui, &open, "nova 2").event.expect("evento");
    assert!(has_divider(&rui, &open), "{:?}", rui.state.timelines[&open].items);
    rui.ok(Command::MarkRead(open.clone()));
    rui.wait("divisor some", |state| {
        (!state.timelines[&open].items.contains(&TimelineItem::NewMessages)).then_some(())
    });
    let fully_read = format!("/user/{}/rooms/{}/account_data/m.fully_read", rui_raw.user, open.as_str());
    assert_eq!(rui_raw.get(&fully_read)["event_id"], json!(last.as_str()));
    rui.wait("zerado", |state| state.room(&open).filter(|r| r.unread == 0).map(|_| ()));

    step("não lida, favorita e avisos");
    rui.ok(Command::SetUnread { room: open.clone(), unread: true });
    rui.wait("marcada", |state| state.room(&open).filter(|r| r.marked_unread).map(|_| ()));
    rui.ok(Command::MarkRead(open.clone()));
    rui.wait("desmarcada", |state| state.room(&open).filter(|r| !r.marked_unread).map(|_| ()));
    rui_raw.account_data(&open, "m.marked_unread", &json!({ "unread": true }));
    rui.wait("marcada em outro aparelho", |state| state.room(&open).filter(|r| r.marked_unread).map(|_| ()));
    rui.ok(Command::SetUnread { room: open.clone(), unread: false });
    for favourite in [true, false] {
        rui.ok(Command::SetFavourite { room: open.clone(), favourite });
        rui.wait("favorita", |state| state.room(&open).filter(|r| r.favourite == favourite).map(|_| ()));
    }
    for mode in [NotifyMode::Muted, NotifyMode::MentionsOnly, NotifyMode::All] {
        rui.ok(Command::SetNotifications { room: open.clone(), mode });
        rui.wait("modo", |state| state.room(&open).filter(|r| r.notify == mode).map(|_| ()));
    }

    step("busca");
    let old = ana_raw.text(&open, "Ação antiga no começo");
    for number in 0..110 {
        ana_raw.text(&open, &format!("enchimento {number}"));
    }
    for number in 0..26 {
        ana_raw.text(&open, &format!("acao recente {number}"));
    }
    say(&mut ana, &open, "texto antes de editar");
    let target = see(&mut ana, &open, "texto antes de editar");
    ana.ok(Command::EditMessage {
        room: open.clone(),
        message: target.id,
        text: "ÇEDILHA depois de editar".into(),
        mentions: Mentions::default(),
    });
    see(&mut rui, &open, "ÇEDILHA depois de editar");
    let edited = search(&mut rui, &open, "cedilha", None);
    assert_eq!(texts(&edited), ["ÇEDILHA depois de editar"]);
    let before = search(&mut rui, &open, "antes de editar", None);
    assert!(before.items.is_empty(), "o texto substituído não aparece: {before:?}");
    let first = search(&mut rui, &open, "AÇÃO", None);
    assert_eq!(first.items.len(), 26, "{:?}", texts(&first));
    assert_eq!(texts(&first)[0], "acao recente 25", "da mais nova para a mais antiga");
    assert_eq!(&*first.items[0].sender.name, ana_name.as_str());
    // Uma busca nova não pode reaproveitar as edições vistas pela anterior.
    let current = see(&mut ana, &open, "ÇEDILHA depois de editar");
    let again = |text: &str| Command::EditMessage {
        room: open.clone(),
        message: current.id.clone(),
        text: text.into(),
        mentions: Mentions::default(),
    };
    ana.ok(again("editada outra vez"));
    see(&mut rui, &open, "editada outra vez");
    assert_eq!(texts(&search(&mut rui, &open, "outra vez", None)), ["editada outra vez"]);
    ana.ok(again("ÇEDILHA depois de editar"));
    see(&mut rui, &open, "ÇEDILHA depois de editar");
    let next = first.next.expect("ainda há histórico");
    let second = search(&mut rui, &open, "AÇÃO", Some(next));
    assert_eq!(texts(&second), ["Ação antiga no começo"]);
    assert_eq!(second.items[0].event, old);
    assert_eq!(second.next, None);
    assert!(search(&mut rui, &open, "  ", None).items.is_empty());

    step("foco em mensagem antiga");
    // Um aparelho recém-conectado ainda não tem o histórico.
    let mut phone = Device::start("celular", &data_dir("celular"));
    phone.ok(Command::SignInWithPassword {
        server: server(),
        user: rui_name.as_str().into(),
        password: Secret::new(PASSWORD),
    });
    phone.signed_in();
    phone.online();
    phone.wait("canal", |state| state.room(&open).map(|_| ()));
    phone.ok(Command::OpenTimeline(open.clone()));
    see(&mut phone, &open, "ÇEDILHA depois de editar");
    phone.ok(Command::FocusMessage { room: open.clone(), event: old.clone() });
    let focused = phone.wait("foco", |state| {
        let timeline = state.timelines.get(&open)?;
        (timeline.focus.as_ref() == Some(&old) && state.text(&open, "Ação antiga no começo").is_some())
            .then(|| Arc::clone(timeline))
    });
    assert!(phone.state.text(&open, "acao recente 25").is_none());
    assert_eq!(focused.newer, History::Idle);
    let mut pages = 0;
    let mut seen = None;
    while phone.state.timelines[&open].focus.is_some() {
        seen = phone.state.messages(&open).last().and_then(|message| message.event.clone());
        phone.ok(Command::LoadNewer(open.clone()));
        pages += 1;
        assert!(pages < 20, "não voltou ao presente");
        // O retrato novo chega depois da resposta.
        std::thread::sleep(std::time::Duration::from_millis(400));
        phone.ok(Command::SetTyping { room: open.clone(), typing: false });
    }
    let latest = phone.wait("presente", |state| {
        state.text(&open, "ÇEDILHA depois de editar")?;
        state.timelines.get(&open).cloned()
    });
    assert_eq!(latest.newer, History::Complete);
    let seen = seen.expect("passou por alguma página");
    assert!(phone.state.messages(&open).any(|m| m.event.as_ref() == Some(&seen)), "sem buraco: {pages}");
    phone.ok(Command::FocusMessage { room: open.clone(), event: old.clone() });
    phone.ok(Command::FocusLatest(open.clone()));
    phone.wait("presente de novo", |state| {
        let timeline = state.timelines.get(&open)?;
        (timeline.focus.is_none() && state.text(&open, "ÇEDILHA depois de editar").is_some()).then_some(())
    });
    phone.ok(Command::FocusMessage { room: open.clone(), event: old.clone() });
    phone.wait("foco", |state| state.timelines[&open].focus.as_ref().map(|_| ()));
    say(&mut phone, &open, "escrevi do passado");
    phone.wait("envio volta ao presente", |state| {
        (state.timelines[&open].focus.is_none() && state.text(&open, "escrevi do passado").is_some())
            .then_some(())
    });
    let missing = EventId::new("$inexistente");
    phone.call(Command::FocusMessage { room: open.clone(), event: missing }).expect_err("não existe");

    phone.assert_one_reply_each();
    phone.ok(Command::SignOut);

    step("fixadas e link");
    ana.ok(Command::SetPinned { room: open.clone(), event: old.clone(), pinned: true });
    let edited_event = edited.items[0].event.clone();
    ana.ok(Command::SetPinned { room: open.clone(), event: edited_event, pinned: true });
    ana.wait("fixadas", |state| state.room(&open).filter(|r| r.pinned.len() == 2).map(|_| ()));
    ana.wait("mensagem fixada", |state| {
        state.text(&open, "ÇEDILHA depois de editar").filter(|m| m.pinned).map(|_| ())
    });
    let pinned = found(&mut rui, Command::LoadPinned(open.clone()));
    assert_eq!(texts(&pinned), ["ÇEDILHA depois de editar", "Ação antiga no começo"]);
    ana.ok(Command::SetPinned { room: open.clone(), event: old.clone(), pinned: false });
    ana.wait("desafixada", |state| state.room(&open).filter(|r| r.pinned.len() == 1).map(|_| ()));
    let Outcome::Link(link) = rui.ok(Command::MakeMessageLink { room: open.clone(), event: old.clone() })
    else {
        panic!("esperava um link")
    };
    assert!(link.starts_with("https://matrix.to/#/!") && link.contains(&old.as_str()[1..8]), "{link}");
    assert_eq!(rui.room(Command::JoinByAddress(link)), open);

    step("encaminhar de sala cifrada para aberta");
    let group = ana.room(Command::CreateGroup { name: "Segredo".into(), invite: vec![rui_id.clone()] });
    rui.wait("convite", |state| state.room(&group).map(|_| ()));
    rui.ok(Command::Join(group.clone()));
    ana.wait("rui entrou", |state| state.room(&group).filter(|r| r.member_count == 2).map(|_| ()));
    ana.ok(Command::OpenTimeline(group.clone()));
    let photo = png(1200, 900);
    ana.ok(Command::SendFile { room: group.clone(), file: photo.clone(), caption: None, reply_to: None });
    let sent = ana.wait("foto", |state| {
        state.messages(&group).find(|m| matches!(m.body, Body::Image(_)) && m.event.is_some()).cloned()
    });
    ana.ok(Command::Forward { from: group.clone(), message: sent.id, to: vec![open.clone()] });
    let forwarded = bia.wait("foto encaminhada", |state| {
        state.messages(&open).find_map(|m| match &m.body {
            Body::Image(media) => m.event.clone().map(|event| (event, media.clone())),
            _ => None,
        })
    });
    let stored = ana_raw.get(&format!("/rooms/{}/event/{}", open.as_str(), forwarded.0.as_str()));
    assert_eq!(stored["type"], "m.room.message");
    let text = stored.to_string();
    assert!(stored["content"]["url"].is_string() && stored["content"]["file"].is_null(), "{text}");
    assert!(stored["content"]["info"]["thumbnail_file"].is_null(), "{text}");
    assert!(!text.contains("\"key_ops\"") && !text.contains("\"iv\""), "sem chaves: {text}");
    let Outcome::Media(bytes) = bia.ok(Command::LoadMedia(forwarded.1.id)) else { panic!("mídia") };
    assert_eq!(&*bytes, &*photo.bytes);

    step("busca e fixada apagada em sala cifrada");
    rui.ok(Command::OpenTimeline(group.clone()));
    say(&mut ana, &group, "Segredo Guardado");
    see(&mut rui, &group, "Segredo Guardado");
    assert_eq!(texts(&search(&mut rui, &group, "segredo guardado", None)), ["Segredo Guardado"]);
    let doomed = see(&mut ana, &group, "Segredo Guardado");
    let doomed_event = doomed.event.clone().expect("evento");
    ana.ok(Command::SetPinned { room: group.clone(), event: doomed_event, pinned: true });
    ana.ok(Command::DeleteMessage { room: group.clone(), message: doomed.id, reason: None });
    rui.wait("fixada apagada", |state| {
        state.room(&group).filter(|r| r.pinned.len() == 1)?;
        state.text(&group, "Segredo Guardado").is_none().then_some(())
    });
    let pinned = found(&mut rui, Command::LoadPinned(group.clone()));
    assert_eq!(texts(&pinned), ["Deleted"]);

    step("denúncia");
    rui.ok(Command::Report { room: open.clone(), event: Some(old.clone()), reason: "teste".into() });
    rui.ok(Command::Report { room: open.clone(), event: None, reason: "teste".into() });

    step("ignorar e perfil");
    say(&mut bia, &open, "sou a bia");
    see(&mut rui, &open, "sou a bia");
    rui.ok(Command::SetIgnored { user: bia_id.clone(), ignored: true });
    rui.wait("lista", |state| (state.ignored.len() == 1 && state.ignored[0].id == bia_id).then_some(()));
    rui.wait("mensagem some", |state| {
        (state.text(&open, "sou a bia").is_none() && state.text(&open, "escrevi do passado").is_some())
            .then_some(())
    });
    let Outcome::Profile(profile) = rui.ok(Command::LoadProfile(bia_id.clone())) else { panic!("perfil") };
    assert!(profile.ignored && !profile.verified, "{profile:?}");
    assert!(profile.shared_rooms.contains(&open));
    rui.ok(Command::SetIgnored { user: bia_id.clone(), ignored: false });
    rui.wait("lista vazia", |state| state.ignored.is_empty().then_some(()));
    rui.wait("mensagem volta", |state| state.text(&open, "sou a bia").map(|_| ()));
    let Outcome::Profile(profile) = rui.ok(Command::LoadProfile(ana_id.clone())) else { panic!("perfil") };
    assert_eq!(profile.presence, Presence::Online);
    assert!(profile.shared_rooms.contains(&direct) && profile.shared_rooms.contains(&group));

    step("ignorar duas pessoas em seguida");
    let both =
        [&bia_id, &ana_id].map(|user| rui.send(Command::SetIgnored { user: user.clone(), ignored: true }));
    for request in both {
        rui.result(request).expect("ignorar");
    }
    std::thread::sleep(std::time::Duration::from_secs(2));
    let path = format!("/user/{}/account_data/m.ignored_user_list", rui_raw.user);
    let ignored = rui_raw.get(&path);
    assert_eq!(ignored["ignored_users"].as_object().map(serde_json::Map::len), Some(2), "{ignored}");
    assert_eq!(rui.state.ignored.len(), 2);
    for user in [&bia_id, &ana_id] {
        rui.ok(Command::SetIgnored { user: user.clone(), ignored: false });
    }
    rui.wait("ninguém", |state| state.ignored.is_empty().then_some(()));

    step("nome, foto, configurações e criptografia");
    let avatar = Some(png(300, 100));
    ana.ok(Command::SetRoomAvatar { room: open.clone(), image: avatar });
    let avatar = ana.wait("foto da sala", |state| state.room(&open)?.avatar.clone());
    let Outcome::Media(bytes) = ana.ok(Command::LoadMedia(avatar)) else { panic!("mídia") };
    let small = image::load_from_memory(&bytes).expect("imagem");
    assert_eq!(small.width(), small.height(), "avatar quadrado");
    ana.ok(Command::SetRoomAvatar { room: open.clone(), image: None });
    ana.wait("sem foto", |state| state.room(&open).filter(|r| r.avatar.is_none()).map(|_| ()));
    ana.ok(Command::UpdateRoom {
        room: open.clone(), name: Some("praça".into()), topic: None, access: None
    });
    ana.ok(Command::SetHistoryAccess { room: open.clone(), history: HistoryAccess::SinceJoined });
    ana.wait("histórico", |state| {
        state.room(&open).filter(|r| r.history == Some(HistoryAccess::SinceJoined)).map(|_| ())
    });
    bia.ok(Command::SetDisplayName("Bia B.".into()));
    ana.ok(Command::Ban { room: open.clone(), user: bia_id.clone(), reason: None });
    ana.ok(Command::Unban { room: open.clone(), user: bia_id.clone() });
    ana.ok(Command::EnableEncryption(open.clone()));
    ana.wait("cifrada", |state| {
        state.room(&open).filter(|r| r.encryption == Encryption::Encrypted).map(|_| ())
    });
    let expected = |seen: &[Notice]| {
        let renamed = Notice::RoomRenamed { old: Some("aberto".into()), new: "praça".into() };
        [
            Notice::RoomAvatarChanged,
            renamed,
            Notice::SettingsChanged,
            Notice::PinsChanged,
            Notice::EncryptionEnabled,
        ]
        .iter()
        .all(|wanted| seen.contains(wanted))
            && seen
                .iter()
                .any(|n| matches!(n, Notice::NameChanged { new: Some(new), .. } if &**new == "Bia B."))
            && seen.iter().any(|n| matches!(n, Notice::Unbanned(person) if person.id == bia_id))
    };
    let started = std::time::Instant::now();
    while !expected(&notices(&ana, &open)) {
        ana.ok(Command::SetTyping { room: open.clone(), typing: false });
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(started.elapsed().as_secs() < 30, "avisos: {:?}", notices(&ana, &open));
    }

    step("convite recusado");
    let refused = ana.room(Command::CreateGroup { name: "Recusa".into(), invite: vec![bia_id.clone()] });
    ana.ok(Command::OpenTimeline(refused.clone()));
    bia.wait("convite", |state| state.room(&refused).map(|_| ()));
    bia.ok(Command::Leave(refused.clone()));
    let started = std::time::Instant::now();
    while !notices(&ana, &refused).contains(&Notice::InviteDeclined) {
        ana.ok(Command::SetTyping { room: refused.clone(), typing: false });
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert!(started.elapsed().as_secs() < 30, "avisos: {:?}", notices(&ana, &refused));
    }

    step("presença de quem sai");
    rui.ok(Command::SignOut);
    ana.wait("offline", |state| {
        let room = state.room(&direct)?;
        matches!(room.kind, RoomKind::Direct { presence: Presence::Offline, .. }).then_some(())
    });

    ana.assert_one_reply_each();
    rui.assert_one_reply_each();
    bia.assert_one_reply_each();
    ana.ok(Command::SignOut);
    bia.ok(Command::SignOut);
    step("tudo certo");
}
