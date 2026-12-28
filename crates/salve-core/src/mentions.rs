//! Encode mentions as matrix.to links and `m.mentions`. Accept either form when reading.

use matrix_sdk::{
    Room as SdkRoom,
    ruma::{
        MatrixToUri, OwnedUserId, UserId,
        events::{
            Mentions,
            room::message::{MessageType, RoomMessageEventContentWithoutRelation, TextMessageEventContent},
        },
        matrix_uri::MatrixId,
        serde::Raw,
    },
};
use pulldown_cmark::{Event, Parser, Tag};
use salve_api::Person;
use std::collections::BTreeSet;

/// Match whole words only. `@ana` must skip `@anabela` and `@ana:example.org`.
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

/// Replace each `@name` outside code with a Markdown link. A backtick left open is literal text.
fn link(text: &str, people: &[(&str, &UserId)]) -> String {
    let mut marked = String::with_capacity(text.len());
    let mut end = 0;
    for (event, code) in Parser::new(text).into_offset_iter() {
        if matches!(event, Event::Code(_) | Event::Start(Tag::CodeBlock(_))) {
            link_prose(&mut marked, &text[end..code.start], people);
            end = code.end;
            marked.push_str(&text[code]);
        }
    }
    link_prose(&mut marked, &text[end..], people);
    marked
}

fn link_prose(marked: &mut String, mut rest: &str, people: &[(&str, &UserId)]) {
    loop {
        // Prefer earlier matches and break ties by longest name.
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

/// Build the message content and its mentions.
pub(crate) async fn content(
    room: &SdkRoom,
    text: &str,
    cited: &salve_api::Mentions,
) -> RoomMessageEventContentWithoutRelation {
    // A hidden name is not an instruction to notify someone. Only scan
    // the text that will be visible in the plain-text fallback.
    let visible = salve_api::spoiler::display(text, false);
    let people: Vec<(&str, OwnedUserId)> = cited
        .people
        .iter()
        .filter_map(|person| Some((&*person.name, UserId::parse(person.id.as_str()).ok()?)))
        .filter(|(name, user)| {
            find_word(&visible, &format!("@{name}")).is_some() || visible.contains(user.as_str())
        })
        .collect();
    let mut mentions = Mentions::new();
    mentions.user_ids = people.iter().map(|(_, user)| user.clone()).collect();
    // Fully qualified user IDs typed into the text.
    for word in visible.split_whitespace() {
        let word = word.trim_end_matches([',', '.', '!', '?', ':', ';', ')']);
        if word.starts_with('@')
            && let Ok(user) = UserId::parse(word)
            && matches!(room.get_member_no_sync(&user).await, Ok(Some(_)))
        {
            mentions.user_ids.insert(user);
        }
    }
    if cited.everyone
        && (find_word(&visible, "@sala").is_some() || find_word(&visible, "@room").is_some())
        && let Some(me) = room.client().user_id()
    {
        mentions.room = room.power_levels_or_default().await.user_can_trigger_room_notification(me);
    }

    let borrowed: Vec<(&str, &UserId)> = people.iter().map(|(name, user)| (*name, &**user)).collect();
    let mut content = if let std::borrow::Cow::Owned(plain) = visible {
        let html = crate::spoilers::html(text, |part| link(part, &borrowed));
        RoomMessageEventContentWithoutRelation::text_html(plain, html)
    } else {
        ordinary(text, &borrowed)
    };
    content.mentions = Some(mentions);
    content
}

fn ordinary(text: &str, people: &[(&str, &UserId)]) -> RoomMessageEventContentWithoutRelation {
    let marked = link(text, people);
    if marked == text {
        RoomMessageEventContentWithoutRelation::text_markdown(text)
    } else {
        let mut message = TextMessageEventContent::markdown(marked);
        // Preserve the original plain text.
        message.body = text.to_owned();
        RoomMessageEventContentWithoutRelation::new(MessageType::Text(message))
    }
}

/// Collect each HTML user link and its label.
fn links(html: &str) -> Vec<(OwnedUserId, String)> {
    // Exclude the quoted message from the sender's mentions.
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

/// User links in an incoming message.
pub(crate) fn linked(kind: &MessageType) -> Vec<(OwnedUserId, String)> {
    let formatted = match kind {
        MessageType::Text(text) => text.formatted.as_ref(),
        MessageType::Notice(text) => text.formatted.as_ref(),
        MessageType::Emote(text) => text.formatted.as_ref(),
        _ => None,
    };
    formatted.map(|formatted| links(&formatted.body)).unwrap_or_default()
}

/// Whether `m.mentions` notifies `me`, for events whose SDK content type drops the field.
pub(crate) fn notifies<T>(event: &Raw<T>, me: &UserId) -> bool {
    let Ok(Some(mut content)) = event.get_field::<serde_json::Value>("content") else { return false };
    serde_json::from_value::<Mentions>(content["m.mentions"].take())
        .is_ok_and(|mentions| mentions.room || mentions.user_ids.contains(me))
}

/// Mentions in an incoming message.
#[derive(Default)]
pub(crate) struct Cited {
    /// User ID and display name from the link, when present.
    pub(crate) people: Vec<(OwnedUserId, Option<String>)>,
    pub(crate) me: bool,
}

/// Merge `m.mentions` and user links. Prefix names with `@` for clients such as Element that omit it from
/// plain text.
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
        // Empty labels have no location in the text where we can insert an @.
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

/// Use the displayed name so the UI can find it in the message.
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
    fn a_lone_backtick_does_not_hide_the_names_after_it() {
        let people = [("Ana", user_id!("@a:x"))];
        assert_eq!(
            link("press ` and call @Ana", &people),
            "press ` and call [@Ana](https://matrix.to/#/@a:x)"
        );
        assert_eq!(link("```\n@Ana\n```", &people), "```\n@Ana\n```");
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
