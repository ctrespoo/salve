//! Menções: no envio viram link matrix.to e `m.mentions`; no recebimento, as duas formas contam.

use matrix_sdk::{
    Room as SdkRoom,
    ruma::{
        MatrixToUri, OwnedUserId, UserId,
        events::{
            Mentions,
            room::message::{MessageType, RoomMessageEventContentWithoutRelation, TextMessageEventContent},
        },
        matrix_uri::MatrixId,
    },
};
use salve_api::Person;
use std::collections::BTreeSet;

/// Onde `wanted` aparece como palavra: `@ana` não vale dentro de `@anabela` nem de `@ana:servidor`.
fn find_word(text: &str, wanted: &str) -> Option<usize> {
    text.match_indices(wanted).map(|(at, _)| at).find(|&at| {
        let before = text[..at].chars().next_back();
        let mut after = text[at + wanted.len()..].chars();
        let glued = match after.next() {
            Some(':') => after.next().is_some_and(char::is_alphanumeric),
            next => next.is_some_and(char::is_alphanumeric),
        };
        !glued && !before.is_some_and(char::is_alphanumeric)
    })
}

/// Troca cada `@nome` fora de trechos de código por um link em markdown.
fn link(text: &str, people: &[(&str, &UserId)]) -> String {
    let mut marked = String::with_capacity(text.len());
    for (index, part) in text.split('`').enumerate() {
        if index > 0 {
            marked.push('`');
        }
        if index % 2 == 1 {
            marked.push_str(part);
            continue;
        }
        let mut rest = part;
        loop {
            // O primeiro que aparecer; entre dois no mesmo lugar, o nome mais longo.
            let next = people
                .iter()
                .filter_map(|(name, user)| {
                    let wanted = format!("@{name}");
                    Some((find_word(rest, &wanted)?, wanted, user))
                })
                .min_by_key(|(at, wanted, _)| (*at, usize::MAX - wanted.len()));
            let Some((at, wanted, user)) = next else { break };
            marked.push_str(&rest[..at]);
            marked.push('[');
            for character in wanted.chars() {
                if matches!(character, '\\' | '[' | ']' | '*' | '_' | '~' | '<') {
                    marked.push('\\');
                }
                marked.push(character);
            }
            marked.push_str(&format!("]({})", user.matrix_to_uri()));
            rest = &rest[at + wanted.len()..];
        }
        marked.push_str(rest);
    }
    marked
}

/// Conteúdo de uma mensagem de texto com o que ela cita.
pub(crate) async fn content(
    room: &SdkRoom,
    text: &str,
    cited: &salve_api::Mentions,
) -> RoomMessageEventContentWithoutRelation {
    let people: Vec<(&str, OwnedUserId)> = cited
        .people
        .iter()
        .filter_map(|person| Some((&*person.name, UserId::parse(person.id.as_str()).ok()?)))
        .filter(|(name, user)| find_word(text, &format!("@{name}")).is_some() || text.contains(user.as_str()))
        .collect();
    let mut mentions = Mentions::new();
    mentions.user_ids = people.iter().map(|(_, user)| user.clone()).collect();
    // Identificadores completos (`@nome:servidor`) digitados no texto.
    for word in text.split_whitespace() {
        let word = word.trim_end_matches([',', '.', '!', '?', ':', ';', ')']);
        if word.starts_with('@')
            && let Ok(user) = UserId::parse(word)
            && matches!(room.get_member_no_sync(&user).await, Ok(Some(_)))
        {
            mentions.user_ids.insert(user);
        }
    }
    if cited.everyone
        && (find_word(text, "@sala").is_some() || find_word(text, "@room").is_some())
        && let Some(me) = room.client().user_id()
    {
        mentions.room = room.power_levels_or_default().await.user_can_trigger_room_notification(me);
    }

    let borrowed: Vec<(&str, &UserId)> = people.iter().map(|(name, user)| (*name, &**user)).collect();
    let marked = link(text, &borrowed);
    let mut content = if marked == text {
        RoomMessageEventContentWithoutRelation::text_markdown(text)
    } else {
        let mut message = TextMessageEventContent::markdown(marked);
        // O texto simples continua sendo o que a pessoa escreveu.
        message.body = text.to_owned();
        RoomMessageEventContentWithoutRelation::new(MessageType::Text(message))
    };
    content.mentions = Some(mentions);
    content
}

/// Pessoas apontadas por links no HTML, com o rótulo de cada um.
fn links(html: &str) -> Vec<(OwnedUserId, String)> {
    // A citação da resposta não é o que esta pessoa escreveu.
    let html = html.rsplit_once("</mx-reply>").map_or(html, |(_, rest)| rest);
    html.split("<a href=\"")
        .skip(1)
        .filter_map(|anchor| {
            let (address, rest) = anchor.split_once('"')?;
            let uri = MatrixToUri::parse(address).ok()?;
            let MatrixId::User(user) = uri.id() else { return None };
            let label = rest.split_once('>')?.1.split_once("</a>")?.0;
            let label = label
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&quot;", "\"")
                .replace("&#39;", "'")
                .replace("&amp;", "&");
            Some((user.clone(), label))
        })
        .collect()
}

/// Os links a pessoas de uma mensagem recebida.
pub(crate) fn linked(kind: &MessageType) -> Vec<(OwnedUserId, String)> {
    let formatted = match kind {
        MessageType::Text(text) => text.formatted.as_ref(),
        MessageType::Notice(text) => text.formatted.as_ref(),
        MessageType::Emote(text) => text.formatted.as_ref(),
        _ => None,
    };
    formatted.map(|formatted| links(&formatted.body)).unwrap_or_default()
}

/// O que uma mensagem recebida cita.
#[derive(Default)]
pub(crate) struct Cited {
    /// Pessoa e o nome com que ela aparece no texto, quando há link.
    pub(crate) people: Vec<(OwnedUserId, Option<String>)>,
    pub(crate) me: bool,
}

/// Junta `m.mentions` e os links, e devolve o texto com `@` na frente dos nomes citados: o Element
/// escreve só o nome no texto simples.
pub(crate) fn read(
    body: &mut String,
    kind: &MessageType,
    mentions: Option<&Mentions>,
    me: Option<&UserId>,
) -> Cited {
    let mut cited = Cited::default();
    let mut seen = BTreeSet::new();
    for (user, label) in linked(kind) {
        let name = label.strip_prefix('@').unwrap_or(&label);
        // Um link sem texto não cita ninguém pelo nome, e o "@" cairia em qualquer lugar.
        if !name.is_empty()
            && !body.contains(&format!("@{name}"))
            && !body.contains(user.as_str())
            && let Some(at) = find_word(body, name)
        {
            body.insert(at, '@');
        }
        if seen.insert(user.clone()) {
            let name = (!name.is_empty() && !label.starts_with(user.as_str())).then(|| name.to_owned());
            cited.people.push((user, name));
        }
    }
    if let Some(mentions) = mentions {
        let others = mentions.user_ids.iter().filter(|user| !seen.contains(*user));
        cited.people.extend(others.map(|user| (user.clone(), None)));
        cited.me = mentions.room;
    }
    cited.me |= me.is_some_and(|me| cited.people.iter().any(|(user, _)| user == me));
    cited
}

/// A pessoa citada com o nome que está no texto, para a interface achá-la.
pub(crate) fn named(mut person: Person, name: Option<&str>) -> Person {
    if let Some(name) = name {
        person.name = name.into();
    }
    person
}

#[cfg(test)]
mod tests {
    use super::*;
    use matrix_sdk::ruma::user_id;

    #[test]
    fn links_only_whole_names_outside_code() {
        let people = [("Ana", user_id!("@a:x")), ("Ana Lima", user_id!("@b:x"))];
        assert_eq!(
            link("@Ana Lima e @Ana: `@Ana` @Anabela", &people),
            "[@Ana Lima](https://matrix.to/#/@b:x) e [@Ana](https://matrix.to/#/@a:x): `@Ana` @Anabela"
        );
    }

    #[test]
    fn a_pill_from_element_gains_the_at_sign() {
        let html = r#"<a href="https://matrix.to/#/@rui:x">Rui</a>: veja"#;
        let kind = MessageType::text_html("Rui: veja", html);
        let mut body = "Rui: veja".to_owned();
        let cited = read(&mut body, &kind, None, Some(user_id!("@rui:x")));
        assert_eq!(body, "@Rui: veja");
        assert!(cited.me);
        assert_eq!(cited.people, [(user_id!("@rui:x").to_owned(), Some("Rui".to_owned()))]);
    }

    #[test]
    fn an_empty_link_leaves_the_text_alone() {
        let kind = MessageType::text_html("oi", r#"<a href="https://matrix.to/#/@rui:x"></a>oi"#);
        let mut body = "oi".to_owned();
        let cited = read(&mut body, &kind, None, None);
        assert_eq!(body, "oi");
        assert_eq!(cited.people, [(user_id!("@rui:x").to_owned(), None)]);
    }
}
