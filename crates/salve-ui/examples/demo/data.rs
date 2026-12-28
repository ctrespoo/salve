use super::*;

pub const NOW: i64 = 1_800_000_000_000 / 86_400_000 * 86_400_000 + (20 * 60 + 47) * 60_000;
pub const NAMES: [&str; 9] =
    ["Bia Santos", "Rafa Lima", "Yumi", "Caio Alves", "Ian", "Luna Rocha", "Biscoito", "Dani Costa", "Nico"];
pub const GAME: &[u8] = include_bytes!("../../../../design/art/curva.png");
pub const PORTRAITS: &[u8] = include_bytes!("../../../../design/art/retratos.png");

pub fn user(i: usize) -> Person {
    Person {
        id: UserId::new(format!(
            "@{}:salve.test",
            NAMES[i].split_whitespace().next().unwrap_or_default().to_lowercase()
        )),
        name: if flag("names") && i == 0 {
            sample("Beatriz Santos de Albuquerque e Oliveira · Design, fotografia e direção de arte").into()
        } else {
            NAMES[i].into()
        },
        avatar: (!flag("initials")).then(|| MediaId::new(i.to_string())),
    }
}
pub fn account() -> Account {
    let me = user(4);
    Account {
        user_id: me.id,
        device_id: DeviceId::new("DESKTOP"),
        display_name: me.name,
        avatar: me.avatar,
        management: AccountManagement::InApp,
    }
}
pub fn security() -> Security {
    Security {
        this_device_verified: false,
        recovery: if flag("key") { RecoveryState::Disabled } else { RecoveryState::Incomplete },
        devices: Arc::from([
            Device {
                id: DeviceId::new("DESKTOP"),
                name: "Windows".into(),
                verified: false,
                current: true,
                last_seen_ms: Some(NOW),
            },
            Device {
                id: DeviceId::new("NOTEBOOK"),
                name: if flag("unnamed") { "  " } else { "Notebook" }.into(),
                verified: true,
                current: false,
                last_seen_ms: Some(NOW),
            },
        ]),
    }
}
pub fn members() -> Arc<[Member]> {
    if flag("300") {
        return (0..300)
            .map(|i| Member {
                person: Person {
                    id: UserId::new(format!("@p{i}:salve.test")),
                    name: format!("{} · {}", NAMES[i % 9], i + 1).into(),
                    avatar: Some(MediaId::new(format!("member-{i}"))),
                },
                role: Role::Member,
                presence: Presence::Online,
                state: MemberState::Joined,
                can_moderate: true,
            })
            .collect();
    }
    [0, 4, 3, 5, 1, 2, 7, 8]
        .into_iter()
        .map(|i| Member {
            person: user(i),
            role: match i {
                0 => Role::Admin,
                4 => Role::Moderator,
                _ => Role::Member,
            },
            presence: Presence::Online,
            state: if flag("pending") && i == 7 { MemberState::Invited } else { MemberState::Joined },
            can_moderate: !matches!(i, 0 | 4),
        })
        .collect()
}
fn perms() -> Permissions {
    Permissions {
        send: true,
        invite: true,
        redact_others: true,
        kick: true,
        ban: true,
        change_roles: true,
        change_settings: true,
        manage_channels: true,
        join_call: true,
        pin: true,
        enable_encryption: true,
        mention_everyone: true,
    }
}
pub fn room(name: &str, kind: RoomKind) -> Room {
    Room {
        nickname: Some(user(4).name),
        active_ms: 0,
        id: RoomId::new(name),
        name: sample(name).into(),
        topic: None,
        avatar: None,
        kind,
        membership: Membership::Joined,
        encryption: if flag("unencrypted") { Encryption::NotEncrypted } else { Encryption::Encrypted },
        unread: 0,
        mentions: 0,
        marked_unread: false,
        favourite: flag("favorite") && name == "Bia Santos",
        lists: Arc::default(),
        chat_pinned: flag("pinned") && matches!(name, "Caio Alves" | "Rafa Lima"),
        archived: flag("archived") && matches!(name, "Rafa Lima" | "Praia no sábado"),
        notify: NotifyMode::All,
        access: Some(if flag("public") { Access::Public } else { Access::InviteOnly }),
        history: Some(HistoryAccess::SinceJoined),
        bookmarks: if name == "Bia Santos" && flag("saved") {
            [EventId::new("5-0"), EventId::new("12-4")].into()
        } else {
            Arc::default()
        },
        pinned: Arc::default(),
        latest: None,
        member_count: 8,
        permissions: perms(),
        call: None,
    }
}
pub fn rooms() -> Vec<Arc<Room>> {
    let mut rooms = Vec::new();
    for (i, who, avatar, preview, unread) in [
        (0, "Bia Santos", "0", "Bora correr hoje?", 0),
        (3, "Turma da laje", "laje", "Já tô na sala!", 3),
        (1, "Rafa Lima", "1", "", 1),
        (2, "Yumi", "2", "", 0),
        (7, "Café das seis", "cafe", "combinado!", 0),
        (3, "Caio Alves", "3", "Valeu!", 0),
        (5, "Luna Rocha", "5", "Cheguei em casa", 0),
        (8, "Praia no sábado", "onda", "8h no posto 6?", 0),
        (7, "Dani Costa", "7", "Até amanhã!", 0),
    ] {
        let mut r = room(
            who,
            if avatar.len() > 1 {
                RoomKind::Group
            } else {
                RoomKind::Direct {
                    with: user(i),
                    status: None,
                    presence: if i <= 3 { Presence::Online } else { Presence::Offline },
                }
            },
        );
        if flag("names") && i == 0 {
            r.name = user(i).name;
        }
        r.avatar = (!flag("initials")).then(|| MediaId::new(avatar));
        r.unread = unread;
        if flag("direct-invite") && i == 0 {
            r.membership = Membership::Invited { by: Some(user(0)) }
        }
        if flag("group-invite") && who == "Café das seis" {
            r.membership = Membership::Invited { by: Some(user(7)) }
        }
        if flag("links") && who == "Café das seis" {
            r.id = RoomId::new("!cafe:salve.test")
        }
        if flag("marked") && who == "Café das seis" {
            r.unread = 0;
            r.marked_unread = true
        }
        if flag("read") && i == 0 {
            r.unread = 4;
            r.notify = NotifyMode::Muted
        }
        r.latest = Some(Preview {
            event: None,
            receipt: None,
            pending: false,
            sender: Some(user(if who == "Caio Alves" { 4 } else { i })),
            mine: who == "Caio Alves",
            content: match who {
                "Bia Santos" if flag("rich-text") => PreviewContent::Text(
                    sample("## Corrida de sábado\n\n> A largada mudou para as 19h.").into(),
                ),
                "Bia Santos" if flag("device") => PreviewContent::Undecryptable,
                "Rafa Lima" => PreviewContent::Voice { duration_ms: 12000 },
                "Yumi" => PreviewContent::Image,
                _ => PreviewContent::Text(sample(preview).into()),
            },
            timestamp_ms: NOW - 60_000 * (5 + rooms.len() as i64 * 11),
        });
        if flag("voice-read") && who == "Bia Santos" {
            r.latest = Some(Preview {
                event: None,
                receipt: None,
                pending: false,
                mine: true,
                sender: Some(user(4)),
                content: PreviewContent::Voice { duration_ms: 12000 },
                timestamp_ms: NOW - 2000,
            });
        }
        if flag("changes") && who == "Bia Santos" {
            r.latest = Some(Preview {
                event: None,
                receipt: None,
                sender: Some(user(4)),
                content: PreviewContent::File(sample("Traçado.pdf").into()),
                mine: true,
                pending: true,
                timestamp_ms: NOW - 120_000,
            });
        }
        if flag("missed") && who == "Rafa Lima" {
            r.latest = Some(Preview {
                event: None,
                receipt: None,
                sender: Some(user(1)),
                content: PreviewContent::Call(CallOutcome::Missed),
                mine: false,
                pending: false,
                timestamp_ms: NOW,
            });
            r.unread = 1
        }
        if flag("rich-text") && who == "Café das seis" {
            r.latest = None;
            r.active_ms = NOW - 60_000 * 49;
        } else if flag("rich-text") {
            r.active_ms = r.latest.as_ref().map_or(0, |v| v.timestamp_ms);
        }
        rooms.push(Arc::new(r))
    }
    for (name, kind) in [
        ("avisos", RoomKind::Announcements),
        ("geral", RoomKind::Text),
        ("clipes", RoomKind::Text),
        ("rolês", RoomKind::Text),
        ("Jogando agora", RoomKind::Voice),
        ("Varanda", RoomKind::Voice),
    ] {
        let mut r = room(name, kind);
        r.encryption = Encryption::NotEncrypted;
        match name {
            "geral" => r.topic = Some(sample("O ponto de encontro da turma").into()),
            "avisos" => r.permissions.send = false,
            "clipes" => r.unread = 3,
            "Jogando agora" if !flag("new") => {
                r.call = Some(RoomCall {
                    started_ms: Some(NOW - 1122000),
                    participants: [0, 3, 2, 4]
                        .into_iter()
                        .map(|i| RoomCallMember { person: user(i), sharing: Some(i == 0) })
                        .collect(),
                })
            }
            _ => {}
        }
        rooms.push(Arc::new(r))
    }
    rooms
}
pub fn communities() -> Vec<Arc<Community>> {
    [("Turma da laje", "laje"), ("Trilhas", "floresta"), ("Som", "pista")]
        .into_iter()
        .map(|(name, avatar)| {
            Arc::new(Community {
                access: Some(Access::InviteOnly),
                id: RoomId::new(format!("!{name}")),
                name: sample(name).into(),
                topic: (flag("invitation") && avatar == "laje")
                    .then(|| sample("Corridas, jogos e conversa no fim do dia.").into()),
                avatar: (!flag("initials")).then(|| MediaId::new(avatar)),
                permissions: perms(),
                membership: if flag("invitation") && avatar == "laje" {
                    Membership::Invited { by: Some(user(0)) }
                } else {
                    Membership::Joined
                },
                member_count: if flag("300") { 300 } else { 12 },
                categories: if avatar == "laje" {
                    let mut cats = vec![Category {
                        id: None,
                        name: "".into(),
                        channels: ["avisos", "geral", "clipes", "rolês", "Jogando agora", "Varanda"]
                            .into_iter()
                            .map(|name| Channel {
                                id: RoomId::new(name),
                                name: sample(name).into(),
                                kind: match name {
                                    "avisos" => ChannelKind::Announcements,
                                    "Jogando agora" | "Varanda" => ChannelKind::Voice,
                                    _ => ChannelKind::Text,
                                },
                                access: ChannelAccess::Joined,
                                restricted: name == "avisos",
                            })
                            .collect(),
                    }];
                    if flag("organize") {
                        let names =
                            if flag("en") { ["Games", "Weekend"] } else { ["Jogos", "Fim de semana"] };
                        cats.extend(names.map(|name| Category {
                            id: Some(RoomId::new(name)),
                            name: name.into(),
                            channels: Arc::default(),
                        }));
                    }
                    cats.into()
                } else {
                    Arc::default()
                },
            })
        })
        .collect()
}
pub fn media(id: &str, name: &str, mime: &str) -> Media {
    Media {
        id: MediaId::new(id),
        thumbnail: (id == "game").then(|| MediaId::new(id)),
        file_name: sample(name).into(),
        caption: None,
        spoiler_source: None,
        mime: mime.into(),
        size_bytes: Some(128000),
        width: None,
        height: None,
        duration_ms: Some(12000),
    }
}
pub fn message(i: usize, minute: i64, text: &str) -> Message {
    Message {
        id: MessageId::new(format!("{minute}-{i}")),
        event: Some(EventId::new(format!("{minute}-{i}"))),
        pinned: flag("pins") && minute > 2,
        mentions_me: flag("mention") && minute == 1,
        mentions: Arc::default(),
        read_by: if i == 4 {
            Arc::from([ReadReceipt {
                person: user(0),
                timestamp_ms: Some((NOW - minute * 60000 + 60000).min(NOW)),
            }])
        } else {
            Arc::default()
        },
        sender: user(i),
        mine: i == 4,
        timestamp_ms: NOW - minute * 60000,
        body: Body::Text(text.into()),
        reply_to: None,
        thread: None,
        reactions: Arc::default(),
        change: None,
        emote: false,
        edited: false,
        delivery: if i == 4 { Delivery::Read { by: 1 } } else { Delivery::Sent },
        can_edit: i == 4,
        can_delete: true,
    }
}
pub fn timeline(id: &RoomId) -> Vec<TimelineItem> {
    let mut items = vec![TimelineItem::Day { timestamp_ms: NOW }];
    if flag("threads") && id.as_str() == "Turma da laje" {
        let mut parent = message(0, 21, sample("Quem topa jogar hoje?"));
        let root = EventId::new("21-0");
        parent.thread = Some(ThreadRelation::Root { replies: 2 });
        items.push(TimelineItem::Message(Arc::new(parent)));
        for (i, minute, text) in
            [(5, 19, "Eu! Só preciso terminar uma coisa aqui."), (3, 17, "A sala tá aberta, é só entrar.")]
        {
            let mut m = message(i, minute, sample(text));
            m.thread = Some(ThreadRelation::Reply { root: root.clone() });
            items.push(TimelineItem::Message(Arc::new(m)));
        }
        items.push(TimelineItem::Message(Arc::new(message(1, 4, sample("Olha esse pôr do sol 🌅")))));
        return items;
    }
    if flag("missed") && id.as_str() == "Rafa Lima" {
        items.push(TimelineItem::Notice {
            id: MessageId::new("lost"),
            who: user(1),
            notice: Notice::Call(CallOutcome::Missed),
            timestamp_ms: NOW,
        });
        return items;
    }
    if flag("changes") && id.as_str() == "Bia Santos" {
        let mut first = message(0, 5, sample("Já viu a nova pista?"));
        first.reactions = Arc::from([Reaction {
            key: "❤".into(),
            mine: true,
            pending: true,
            people: Arc::from([user(4)]),
        }]);
        let mut edit = message(4, 4, sample("Encontro às 19h na garagem."));
        edit.change = Some(Change::Editing);
        edit.edited = true;
        let mut deletion = message(4, 3, sample("Apaguei o endereço antigo?"));
        deletion.change = Some(Change::Deleting);
        let mut file = message(4, 2, "");
        file.body = Body::File(media("pdf", "Traçado.pdf", "application/pdf"));
        file.event = None;
        file.delivery = Delivery::Sending { progress_percent: Some(100) };
        items.extend([first, edit, deletion, file].map(|m| TimelineItem::Message(Arc::new(m))));
        return items;
    }
    if flag("call-log") && id.as_str() == "Bia Santos" {
        for (i, outcome) in
            [CallOutcome::Started, CallOutcome::Missed, CallOutcome::Declined].into_iter().enumerate()
        {
            items.push(TimelineItem::Notice {
                id: MessageId::new(format!("call{i}")),
                who: user(if i == 1 { 4 } else { 0 }),
                notice: Notice::Call(outcome),
                timestamp_ms: NOW - (3 - i as i64) * 60000,
            })
        }
        return items;
    }
    if id.as_str() == "geral" && flag("activity") {
        for i in 0..5 {
            items.push(TimelineItem::Notice {
                id: MessageId::new(format!("joined-{i}")),
                who: user(i),
                notice: Notice::Joined,
                timestamp_ms: NOW,
            })
        }
        return items;
    }
    if id.as_str() == "geral" && flag("new") {
        for (i, notice) in [
            Notice::Created,
            Notice::Joined,
            Notice::RoomRenamed { old: None, new: sample("geral").into() },
            Notice::Joined,
        ]
        .into_iter()
        .enumerate()
        {
            items.push(TimelineItem::Notice {
                id: MessageId::new(format!("n{i}")),
                who: user(if flag("repeated") { 0 } else { i }),
                notice,
                timestamp_ms: NOW,
            });
        }
        return items;
    }
    if id.as_str() == "Bia Santos" && flag("device") {
        for i in 0..12 {
            let mut m = message(if i % 2 == 0 { 4 } else { 0 }, 16 - i, "");
            m.body = Body::Undecryptable;
            items.push(TimelineItem::Message(Arc::new(m)));
        }
        return items;
    }
    if flag("rich-text") {
        let messages = if flag("en") {
            [
                "## Saturday race\n\n> The start moved to 7 PM.\n\n- Join **practice**\n- Check the tires\n\n| Driver | Lap |\n| --- | ---: |\n| Bia | 1:42 |\n| Caio | 1:45 |",
                "### Setup\n\n1. Open the console\n2. Paste the command\n\n```rust\nlet track = \"Interlagos\";\n```\n\nI'm going to bed early today 🫩 🫫",
            ]
        } else {
            [
                "## Corrida de sábado\n\n> A largada mudou para as 19h.\n\n- Entrar no **treino**\n- Conferir os pneus\n\n| Piloto | Volta |\n| --- | ---: |\n| Bia | 1:42 |\n| Caio | 1:45 |",
                "### Configuração\n\n1. Abrir o console\n2. Colar o comando\n\n```rust\nlet pista = \"Interlagos\";\n```\n\nHoje eu durmo cedo 🫩 🫫",
            ]
        };
        for (i, text) in messages.into_iter().enumerate() {
            items.push(TimelineItem::Message(Arc::new(message(i * 4, 6 - i as i64, text))));
        }
        return items;
    }
    if flag("markdown") {
        for (i, text) in [
            "**Bora correr?**",
            "Mais detalhes em https://matrix.org",
            "Veja [o site](https://matrix.org) ou matrix:u/ana:matrix.org",
        ]
        .iter()
        .enumerate()
        {
            items.push(TimelineItem::Message(Arc::new(message(0, 12 - i as i64, sample(text)))))
        }
        return items;
    }
    let messages: &[(usize, i64, &str)] = match id.as_str() {
        "Bia Santos" | "geral" if flag("long") => &[
            (0, 22, "Lembrei de uma coisa!"),
            (
                0,
                21,
                "O ponto de encontro mudou. A gente vai sair da praça, passar pela orla e subir pela primeira rua depois do mercado. De lá dá para ver a curva inteira.",
            ),
            (0, 20, "Quem chegar mais tarde pode ir direto para o terraço."),
            (
                2,
                12,
                "O nome do arquivo ficou enorme: CurvaDoSol_VersaoFinalDaEquipeDeFilmagemDaOrlaSemCortes_2026_12_26_Tomada009_ComComentarios",
            ),
            (4, 3, "Perfeito, vou levar a câmera."),
            (4, 2, "Alguém consegue levar um tripé?"),
        ],
        "Bia Santos" | "geral" if flag("consecutive") => &[
            (0, 22, "Vocês viram a atualização?"),
            (0, 21, "Chegou a pista da praia!"),
            (0, 20, "A gente pode testar hoje."),
            (1, 12, "Vou chamar o pessoal."),
            (4, 3, "Tô dentro."),
            (4, 2, "Já entrei na sala."),
        ],
        "Bia Santos" => &[
            (0, 16, "Consegui liberar a pista nova!"),
            (0, 15, "game"),
            (4, 12, "Essa é a da orla?"),
            (0, 8, "audio"),
            (0, 5, "Bora correr hoje?"),
        ],
        "geral" => &[
            (5, 58, "Atualizei o jogo. Hoje tem corrida?"),
            (1, 52, "Quem topa jogar hoje?"),
            (2, 45, "Eu! Só preciso terminar uma coisa aqui."),
            (0, 14, "A sala tá aberta, é só entrar."),
            (3, 11, "Já tô na sala!"),
            (0, 2, "Olha só a pista que eu liberei!"),
            (
                2,
                1,
                if flag("mention") {
                    "@Ian, quero ver essa curva de novo."
                } else {
                    "A da praia? Quero ver essa curva de novo."
                },
            ),
            (4, 0, "Freia depois da placa azul!"),
        ],
        "Jogando agora" => &[
            (0, 17, "Vou compartilhar a tela."),
            (3, 15, "Tô vendo!"),
            (2, 6, "Olha esse pôr do sol 🌅"),
            (4, 3, "Essa curva é a melhor parte!"),
            (0, 2, "Mais uma volta?"),
            (3, 1, "Bora!"),
        ],
        "Café das seis" | "!cafe:salve.test" => &[
            (7, 72, "Hoje tem café na varanda?"),
            (1, 70, "Levo o bolo! Alguém tem a receita do pão de queijo?"),
            (5, 67, "Tá na mão."),
            (5, 66, "pdf"),
            (4, 56, "Passo aí às seis. Levo o café."),
            (7, 44, "Combinado!"),
        ],
        _ => &[],
    };
    for &(i, min, text) in messages {
        let mut m = message(i, min, sample(text));
        if flag("links") && min == 5 {
            m.body = Body::Text("https://matrix.to/#/!cafe:salve.test/$bolo".into())
        }
        if flag("links") && min == 72 {
            m.event = Some(EventId::new("$bolo"))
        }
        if flag("receipts") {
            m.read_by = if min == 5 {
                Arc::from([ReadReceipt { person: user(0), timestamp_ms: Some(m.timestamp_ms + 9000) }])
            } else {
                Arc::default()
            }
        }
        match text {
            "game" => m.body = Body::Image(media("game", "Curva do Sol.png", "image/png")),
            "audio" => {
                m.body = Body::Voice {
                    media: media("audio", "voz.wav", "audio/wav"),
                    waveform: (0..56).map(|i| ((i * 71 + 13) % 244) as u8).collect(),
                }
            }
            "pdf" => m.body = Body::File(media("pdf", "Pão de queijo.pdf", "application/pdf")),
            "Essa é a da orla?" => {
                m.reply_to = Some(Reply {
                    event: EventId::new("16-0"),
                    id: MessageId::new("16-0"),
                    sender: Some(user(0)),
                    preview: Some(PreviewContent::Text(sample("Consegui liberar a pista nova!").into())),
                })
            }
            _ => {}
        }
        if matches!(min, 15 | 45 | 1) || flag("menu") && min == 12 {
            m.reactions = Arc::from([Reaction {
                pending: false,
                key: if min == 1 { "🔥" } else { "❤️" }.into(),
                mine: false,
                people: if id.as_str() == "Bia Santos" {
                    Arc::from([user(0)])
                } else if min == 45 {
                    Arc::from([user(0), user(1)])
                } else {
                    Arc::from([user(1)])
                },
            }])
        }
        items.push(TimelineItem::Message(Arc::new(m)))
    }
    if flag("poll") && matches!(id.as_str(), "Bia Santos" | "geral") {
        let mut m = message(4, 0, "");
        m.id = MessageId::new("poll");
        m.event = Some(EventId::new("poll"));
        m.can_edit = false;
        let en = flag("en");
        let choices = if en {
            ["At 7 pm", "At 8 pm", "After dinner"]
        } else {
            ["Às 19h", "Às 20h", "Depois do jantar"]
        };
        let group = id.as_str() == "geral";
        m.body = Body::Poll(Poll {
            question: if en { "What time should we race?" } else { "Que horas começa a corrida?" }.into(),
            options: choices
                .into_iter()
                .enumerate()
                .map(|(i, text)| PollOption {
                    id: i.to_string().into(),
                    text: text.into(),
                    selected: false,
                    votes: Some(if group { [1, 3, 1][i] } else { [0, 1, 0][i] }),
                })
                .collect(),
            max_selections: 1,
            closed: false,
            voters: Some(if group { 5 } else { 1 }),
        });
        items.push(TimelineItem::Message(Arc::new(m)));
    }
    if flag("voice-read") && id.as_str() == "Bia Santos" {
        let mut m = message(4, 0, "");
        m.id = MessageId::new("voice-read");
        m.event = Some(EventId::new("voice-read"));
        m.body = Body::Voice {
            media: media("audio", "voz.wav", "audio/wav"),
            waveform: (0..56).map(|i| ((i * 71 + 13) % 244) as u8).collect(),
        };
        m.delivery = Delivery::Read { by: 1 };
        items.push(TimelineItem::Message(Arc::new(m)));
    }
    items
}
pub fn call(room: RoomId) -> Call {
    Call {
        microphone: true,
        deafened: false,
        room,
        phase: CallPhase::Connected,
        connected_at_ms: Some(NOW - 1122000),
        participants: [4, 0, 3, 2]
            .into_iter()
            .map(|i| Participant {
                connected: true,
                deafened: false,
                undecryptable: false,
                person: user(i),
                device: DeviceId::new(i.to_string()),
                me: i == 4,
                speaking: i == 3,
                microphone: Some(i != 2),
                camera: (i == 2).then(|| TrackId::new("cam")),
                share: (i == 0).then(|| RemoteShare {
                    track: TrackId::new("race"),
                    has_audio: true,
                    volume_percent: 70,
                }),
                volume_percent: 100,
            })
            .collect(),
        quality: CallQuality::Good,
        encrypted: true,
        share: ShareState::Off,
        watching: None,
        problem: None,
    }
}
