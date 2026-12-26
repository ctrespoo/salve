//! Busca e mensagens fixadas. A busca percorre o histórico no aparelho: o servidor não lê conversas
//! cifradas.

use crate::{
    error::{self, Result},
    mentions, rooms,
    session::Session,
    timeline,
};
use matrix_sdk::{
    Room as SdkRoom,
    deserialized_responses::TimelineEvent,
    room::MessagesOptions,
    ruma::{
        EventId as SdkEventId, OwnedEventId, OwnedUserId, UInt,
        events::{
            AnySyncMessageLikeEvent, AnySyncTimelineEvent, SyncMessageLikeEvent,
            relation::RelationType,
            room::message::{MessageType, OriginalSyncRoomMessageEvent, Relation},
        },
    },
};
use salve_api::{EventId, FoundMessage, FoundMessages, Outcome, PreviewContent, RoomId};
use std::collections::HashMap;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// Trabalho máximo de um pedido: `PAGES` páginas de `PAGE` eventos.
const PAGES: usize = 8;
const PAGE: u32 = 100;
/// Com isto em mãos o pedido já pode responder.
const ENOUGH: usize = 25;
const MAX_PINNED: usize = 50;

/// Edições já vistas: a original costuma vir numa página posterior.
/// Por mensagem e autor: a edição de outra pessoa não vale nem pode tomar o lugar da verdadeira.
pub(crate) type Edits = HashMap<(OwnedEventId, OwnedUserId), MessageType>;

/// Sem maiúsculas nem acentos.
fn fold(text: &str) -> String {
    text.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

/// Respostas de clientes antigos repetem a mensagem citada no começo do texto.
fn without_quote(body: &str) -> &str {
    if body.starts_with("> <") { body.split_once("\n\n").map_or(body, |(_, rest)| rest) } else { body }
}

fn content_of(kind: &MessageType) -> PreviewContent {
    match timeline::message_preview(kind) {
        PreviewContent::Text(text) => {
            let mut body = without_quote(&text).to_owned();
            mentions::read(&mut body, kind, None, None);
            PreviewContent::Text(body.into())
        }
        other => other,
    }
}

fn message_like(event: &TimelineEvent) -> Option<AnySyncMessageLikeEvent> {
    match event.raw().deserialize().ok()? {
        AnySyncTimelineEvent::MessageLike(event) => Some(event),
        AnySyncTimelineEvent::State(_) => None,
    }
}

fn text_message(event: AnySyncMessageLikeEvent) -> Option<OriginalSyncRoomMessageEvent> {
    match event {
        AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(message)) => Some(message),
        _ => None,
    }
}

async fn found(
    session: &Session,
    room: &SdkRoom,
    id: &SdkEventId,
    sender: &matrix_sdk::ruma::UserId,
    timestamp: u64,
    content: PreviewContent,
) -> FoundMessage {
    FoundMessage {
        event: EventId::new(id.as_str()),
        sender: rooms::person(session, room, sender).await,
        timestamp_ms: i64::try_from(timestamp).unwrap_or(i64::MAX),
        content,
    }
}

impl Session {
    pub(crate) async fn search_messages(
        &self,
        id: &RoomId,
        query: &str,
        from: Option<&str>,
    ) -> Result<Outcome> {
        let room = self.room(id)?;
        let wanted = fold(query.trim());
        let mut items = Vec::new();
        let mut from = from.map(ToOwned::to_owned);
        if wanted.is_empty() {
            return Ok(Outcome::Messages(FoundMessages { items: items.into(), next: None }));
        }
        // Nomes dos remetentes.
        if let Err(error) = room.sync_members().await {
            log::debug!("membros indisponíveis: {error}");
        }
        let mut edits = self.search_edits.borrow_mut().remove(room.room_id()).unwrap_or_default();
        // Uma busca nova recomeça: o que sobrou da anterior pode já ter sido editado de novo.
        if from.is_none() {
            edits.clear();
        }
        for page_number in 0..PAGES {
            let mut options = MessagesOptions::backward();
            options.from.clone_from(&from);
            options.limit = UInt::from(PAGE);
            let page = match room.messages(options).await {
                Ok(page) => page,
                // O que já foi achado não se perde: a próxima chamada continua daqui.
                Err(_) if page_number > 0 => break,
                Err(error) => return Err(error::sdk(error)),
            };
            for message in page.chunk.iter().filter_map(message_like).filter_map(text_message) {
                if let Some(Relation::Replacement(edit)) = message.content.relates_to {
                    // Da mais nova para a mais antiga: a primeira edição vista é a que vale.
                    edits.entry((edit.event_id, message.sender)).or_insert(edit.new_content.msgtype);
                    continue;
                }
                let original = (message.event_id.clone(), message.sender.clone());
                let kind = edits.get(&original).unwrap_or(&message.content.msgtype);
                if self.is_ignored(&message.sender) || !fold(without_quote(kind.body())).contains(&wanted) {
                    continue;
                }
                let time = message.origin_server_ts.0.into();
                let content = content_of(kind);
                items.push(found(self, &room, &message.event_id, &message.sender, time, content).await);
            }
            let end = page.end.filter(|end| from.as_ref() != Some(end));
            from = end;
            if from.is_none() || items.len() >= ENOUGH {
                break;
            }
        }
        if from.is_some() {
            self.search_edits.borrow_mut().insert(room.room_id().to_owned(), edits);
        }
        Ok(Outcome::Messages(FoundMessages { items: items.into(), next: from.map(Into::into) }))
    }

    pub(crate) async fn load_pinned(&self, id: &RoomId) -> Result<Outcome> {
        let room = self.room(id)?;
        let pinned = room.load_pinned_events().await.map_err(error::sdk)?.unwrap_or_default();
        if let Err(error) = room.sync_members().await {
            log::debug!("membros indisponíveis: {error}");
        }
        let mut items = Vec::with_capacity(pinned.len().min(MAX_PINNED));
        for id in pinned.iter().rev().take(MAX_PINNED) {
            let replacements = Some(vec![RelationType::Replacement]);
            let (event, edits) = match room.load_or_fetch_event_with_relations(id, replacements, None).await {
                Ok(found) => found,
                Err(error) => {
                    log::debug!("fixada {id} indisponível: {error}");
                    continue;
                }
            };
            let Some(event) = message_like(&event) else { continue };
            let sender = event.sender().to_owned();
            if self.is_ignored(&sender) {
                continue;
            }
            let time = event.origin_server_ts().0.into();
            let content = if matches!(event, AnySyncMessageLikeEvent::RoomEncrypted(_)) {
                PreviewContent::Undecryptable
            } else if event.is_redacted() {
                PreviewContent::Deleted
            } else if matches!(event, AnySyncMessageLikeEvent::Sticker(_)) {
                PreviewContent::Image
            } else if let Some(message) = text_message(event) {
                let edited = edits
                    .iter()
                    .filter_map(message_like)
                    .filter_map(text_message)
                    .filter(|edit| edit.sender == sender)
                    .max_by_key(|edit| edit.origin_server_ts)
                    .and_then(|edit| match edit.content.relates_to {
                        Some(Relation::Replacement(edit)) => Some(edit.new_content.msgtype),
                        _ => None,
                    });
                content_of(edited.as_ref().unwrap_or(&message.content.msgtype))
            } else {
                PreviewContent::Other
            };
            items.push(found(self, &room, id, &sender, time, content).await);
        }
        items.sort_by_key(|item| std::cmp::Reverse(item.timestamp_ms));
        Ok(Outcome::Messages(FoundMessages { items: items.into(), next: None }))
    }
}

#[cfg(test)]
mod tests {
    use super::fold;

    #[test]
    fn folding_ignores_case_and_accents() {
        assert_eq!(fold("AÇÃO é Ótima"), "acao e otima");
    }
}
