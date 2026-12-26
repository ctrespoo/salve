//! Chaves de reação e o que a conta já reagiu.

use crate::queue;
use matrix_sdk::{
    Room as SdkRoom,
    ruma::{
        EventId, OwnedEventId, UserId,
        events::{
            AnyMessageLikeEventContent, AnySyncMessageLikeEvent, AnySyncTimelineEvent, relation::RelationType,
        },
    },
    send_queue::{LocalEcho, LocalEchoContent},
};

/// Pede a forma de emoji; sem ele, os símbolos abaixo saem como texto, em contorno.
const EMOJI_STYLE: char = '\u{fe0f}';
const TEXT_BY_DEFAULT: &str = "©®‼⁉™☀☁☝☠☮☯☹☺♥♻⚠✈✉✌✍✏✔✖❣❤";

/// Para comparar: clientes diferentes escrevem o mesmo emoji com e sem o seletor.
pub(crate) fn plain(key: &str) -> String {
    key.replace(EMOJI_STYLE, "")
}

/// A forma que se envia e se mostra.
pub(crate) fn styled(key: &str) -> String {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(symbol), None) if TEXT_BY_DEFAULT.contains(symbol) => format!("{symbol}{EMOJI_STYLE}"),
        _ => key.to_owned(),
    }
}

/// Se o pedido na fila acrescenta esta reação ao evento.
pub(crate) fn adds(echo: &LocalEcho, target: &EventId, key: &str) -> bool {
    let LocalEchoContent::Event { serialized_event, .. } = &echo.content else { return false };
    matches!(serialized_event.deserialize(), Ok(AnyMessageLikeEventContent::Reaction(reaction))
        if reaction.relates_to.event_id == target && plain(&reaction.relates_to.key) == key)
}

/// Se o pedido na fila retira uma destas reações.
pub(crate) fn removes(echo: &LocalEcho, reactions: &[OwnedEventId]) -> bool {
    matches!(&echo.content, LocalEchoContent::Redaction { redacts, .. } if reactions.contains(redacts))
}

/// Alvo e chave de uma reação desta conta.
fn annotation(
    event: &matrix_sdk::deserialized_responses::TimelineEvent,
    me: &UserId,
) -> Option<(OwnedEventId, String)> {
    let Ok(AnySyncTimelineEvent::MessageLike(AnySyncMessageLikeEvent::Reaction(event))) =
        event.raw().deserialize()
    else {
        return None;
    };
    let event = event.as_original()?;
    let relation = &event.content.relates_to;
    (event.sender == me).then(|| (relation.event_id.clone(), plain(&relation.key)))
}

/// Os eventos com que a conta reagiu a `target` usando a chave.
pub(crate) async fn own(room: &SdkRoom, me: &UserId, target: &EventId, key: &str) -> Vec<OwnedEventId> {
    let Ok((cache, _handles)) = queue::event_cache(room).await else { return Vec::new() };
    let relations = cache.find_event_relations(target, Some(vec![RelationType::Annotation])).await;
    relations
        .unwrap_or_default()
        .iter()
        .filter(|event| annotation(event, me).is_some_and(|(_, other)| other == key))
        .filter_map(|event| event.event_id().map(ToOwned::to_owned))
        .collect()
}

/// Reações que estão sendo retiradas: evento reagido e chave.
pub(crate) async fn leaving(
    room: &SdkRoom,
    me: &UserId,
    pending: &[LocalEcho],
) -> Vec<(OwnedEventId, String)> {
    let mut leaving = Vec::new();
    let redactions = pending.iter().filter_map(|echo| match &echo.content {
        LocalEchoContent::Redaction { redacts, .. } => Some(redacts),
        LocalEchoContent::Event { .. } | LocalEchoContent::React { .. } => None,
    });
    for redacts in redactions {
        let Ok((cache, _handles)) = queue::event_cache(room).await else { break };
        if let Ok(Some(event)) = cache.find_event(redacts).await {
            leaving.extend(annotation(&event, me));
        }
    }
    leaving
}

#[cfg(test)]
mod tests {
    use super::{plain, styled};

    #[test]
    fn spellings_of_the_same_emoji_meet() {
        assert_eq!(styled("❤"), "❤\u{fe0f}");
        assert_eq!(styled("❤\u{fe0f}"), "❤\u{fe0f}");
        assert_eq!(plain("❤\u{fe0f}"), plain("❤"));
        assert_eq!(styled("👍"), "👍");
        assert_eq!(styled("ok"), "ok");
    }
}
