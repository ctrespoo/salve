//! Search, pinned messages and private bookmarks. Decrypt and match history
//! locally so the query stays on the device.

mod date;
mod finder;

use crate::{
    error::{self, Result},
    formatted::without_quote,
    mentions, rooms,
    session::Session,
    timeline,
};
use futures_util::StreamExt;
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
use salve_api::text::search_key as fold;
use salve_api::{Body, EventId, FoundMessage, FoundMessages, Outcome, PreviewContent, RoomId, SharedFilter};
use std::{
    borrow::Cow,
    collections::{HashMap, VecDeque},
    sync::Arc,
};

/// Maximum work per request is `PAGES` pages of `PAGE` events.
const PAGES: usize = 8;
const PAGE: u32 = 100;
/// Return early after a page yields enough matches.
const ENOUGH: usize = 25;
const MAX_PINNED: usize = 50;

/// Edits can precede originals in a reverse scan. Match both event and author
/// so a replacement from a different sender cannot displace a valid edit.
type Edits = HashMap<(OwnedEventId, OwnedUserId), MessageType>;

pub(crate) struct Resolved {
    pub(crate) message: FoundMessage,
    /// What a message search matches, absent when there is nothing to search.
    text: Option<String>,
    pub(crate) thread: Option<EventId>,
    pub(crate) mentions_me: bool,
}

/// A search may pause while a gallery or another search scans the same room.
/// Keep unfinished replacements attached to the *individual* continuation.
/// Neither search terms nor the history itself are persisted.
#[derive(Default)]
pub(crate) struct Searches {
    sequence: u64,
    paused: VecDeque<Scan>,
    finder: finder::Finder,
}

struct Scan {
    cursor: Arc<str>,
    room: RoomId,
    position: String,
    edits: Edits,
}

impl Searches {
    // The UI normally needs one active query. Allow overlap without retaining
    // an unbounded number of abandoned searches or their decrypted edits.
    const MAX_PENDING: usize = 8;

    fn resume(&mut self, room: &RoomId, cursor: &str) -> Result<Scan> {
        let index = self.paused.iter().position(|s| &s.room == room && s.cursor.as_ref() == cursor);
        index.and_then(|i| self.paused.remove(i)).ok_or_else(|| error::not_found("search cursor"))
    }

    fn pause(&mut self, scan: Scan) {
        if self.paused.len() >= Self::MAX_PENDING {
            self.paused.pop_front();
        }
        self.paused.push_back(scan);
    }

    fn save(&mut self, room: &RoomId, position: String, edits: Edits) -> Arc<str> {
        self.sequence = self.sequence.wrapping_add(1);
        let cursor: Arc<str> = format!("scan-{}", self.sequence).into();
        self.pause(Scan { cursor: Arc::clone(&cursor), room: room.clone(), position, edits });
        cursor
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Query<'a> {
    Text(&'a str),
    Shared(SharedFilter),
}

/// Scan visible message text only. Never follow a URL or request a preview.
fn has_link(text: &str) -> bool {
    text.split(|c: char| c.is_whitespace() || "<>[]()".contains(c)).any(|token| {
        let Some((scheme, _)) = token.split_once("://") else {
            return false;
        };
        (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            && url::Url::parse(token.trim_end_matches(['.', ',', ';', ':', '!', '?']))
                .is_ok_and(|url| url.host_str().is_some())
    })
}

fn caption(kind: &MessageType) -> Option<&str> {
    match kind {
        MessageType::Image(v) => v.caption(),
        MessageType::Video(v) => v.caption(),
        MessageType::File(v) => v.caption(),
        MessageType::Audio(v) => v.caption(),
        _ => None,
    }
}

/// The text a message search matches, without revealing spoilers or repeating the quote.
fn searchable(kind: &MessageType) -> Cow<'_, str> {
    crate::spoilers::preview(kind).map_or_else(|| without_quote(kind.body()).into(), Into::into)
}

fn shared(kind: &MessageType, filter: SharedFilter, visible: &str) -> bool {
    match filter {
        SharedFilter::PhotosAndVideos => matches!(kind, MessageType::Image(_) | MessageType::Video(_)),
        SharedFilter::Files => {
            matches!(kind, MessageType::File(_)) || matches!(kind,MessageType::Audio(a) if a.voice.is_none())
        }
        SharedFilter::Voice => matches!(kind,MessageType::Audio(a) if a.voice.is_some()),
        SharedFilter::Links => {
            (matches!(kind, MessageType::Text(_) | MessageType::Notice(_) | MessageType::Emote(_))
                || caption(kind).is_some())
                && has_link(visible)
        }
    }
}

async fn content_of(session: &Session, room: &SdkRoom, kind: &MessageType) -> PreviewContent {
    // A search or bookmark should show the matching caption. A gallery
    // uses the media type instead so it can open the right viewer.
    if let Some(caption) = caption(kind) {
        return PreviewContent::Text(
            crate::spoilers::preview(kind).map_or_else(|| caption.into(), Into::into),
        );
    }
    if let MessageType::Location(place) = kind {
        return PreviewContent::Text(place.body.as_str().into());
    }
    let names = rooms::link_names(session, room, kind).await;
    match timeline::message_preview(kind, &names) {
        PreviewContent::Text(text) => {
            let mut body = text.to_string();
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

fn poll_question(event: &AnySyncMessageLikeEvent) -> Option<&str> {
    use matrix_sdk::ruma::events::poll::unstable_start::UnstablePollStartEventContent;

    if let AnySyncMessageLikeEvent::UnstablePollStart(SyncMessageLikeEvent::Original(poll)) = event
        && let UnstablePollStartEventContent::New(original) = &poll.content
    {
        Some(&original.poll_start.question.text)
    } else {
        None
    }
}

/// What to show for a referenced event whose content cannot be read.
fn unavailable(event: &AnySyncMessageLikeEvent) -> Option<PreviewContent> {
    // A redacted encrypted event is never decrypted, so check for redaction first.
    if event.is_redacted() {
        Some(PreviewContent::Deleted)
    } else if matches!(event, AnySyncMessageLikeEvent::RoomEncrypted(_)) {
        Some(PreviewContent::Undecryptable)
    } else {
        None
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
        attachment: None,
    }
}

impl Session {
    async fn match_page(
        &self,
        room: &SdkRoom,
        chunk: &[TimelineEvent],
        query: Query<'_>,
        edits: &mut Edits,
        items: &mut Vec<FoundMessage>,
    ) {
        for event in chunk.iter().filter_map(message_like) {
            if let Some(question) = poll_question(&event) {
                if let Query::Text(term) = query
                    && !self.is_ignored(event.sender())
                    && fold(question).contains(term)
                {
                    items.push(
                        found(
                            self,
                            room,
                            event.event_id(),
                            event.sender(),
                            event.origin_server_ts().0.into(),
                            crate::polls::preview(question),
                        )
                        .await,
                    );
                }
                continue;
            }
            let Some(message) = text_message(event) else { continue };
            if let Some(Relation::Replacement(edit)) = message.content.relates_to {
                // Scanning backwards, the first edit wins.
                edits.entry((edit.event_id, message.sender)).or_insert(edit.new_content.msgtype);
                continue;
            }
            let original = (message.event_id, message.sender);
            let replacement = edits.remove(&original);
            let kind = replacement.as_ref().unwrap_or(&message.content.msgtype);
            if self.is_ignored(&original.1) {
                continue;
            }
            let visible = searchable(kind);
            let gallery = match query {
                Query::Text(term) if !fold(&visible).contains(term) => continue,
                Query::Shared(filter) if !shared(kind, filter, &visible) => continue,
                Query::Shared(SharedFilter::PhotosAndVideos | SharedFilter::Files | SharedFilter::Voice) => {
                    true
                }
                Query::Text(_) | Query::Shared(SharedFilter::Links) => false,
            };
            let time = message.origin_server_ts.0.into();
            let content = if gallery {
                timeline::message_preview(kind, &Default::default())
            } else {
                content_of(self, room, kind).await
            };
            let mut result = found(self, room, &original.0, &original.1, time, content).await;
            if gallery {
                result.attachment = match timeline::attachment_body(self, kind) {
                    Body::Image(v) | Body::Video(v) | Body::File(v) | Body::Voice { media: v, .. } => {
                        Some(Arc::new(v))
                    }
                    _ => None,
                }
            }
            items.push(result);
        }
    }

    pub(crate) async fn search_messages(
        &self,
        id: &RoomId,
        query: Query<'_>,
        from: Option<&str>,
    ) -> Result<Outcome> {
        let room = self.room(id)?;
        let folded;
        let query = match query {
            Query::Text(text) => {
                folded = fold(text.trim());
                if folded.is_empty() {
                    return Ok(Outcome::Messages(FoundMessages { items: Arc::default(), next: None }));
                }
                Query::Text(&folded)
            }
            Query::Shared(filter) => Query::Shared(filter),
        };
        let mut items = Vec::new();
        if let Err(error) = room.sync_members().await {
            log::debug!("Members unavailable: {error}");
        }
        let (mut from, mut edits, resume) = if let Some(cursor) = from {
            let scan = self.searches.borrow_mut().resume(id, cursor)?;
            (Some(scan.position), scan.edits, Some(scan.cursor))
        } else {
            (None, Edits::default(), None)
        };
        for page_number in 0..PAGES {
            let mut options = MessagesOptions::backward();
            options.from.clone_from(&from);
            options.limit = UInt::from(PAGE);
            let page = match room.messages(options).await {
                Ok(page) => page,
                // Return earlier matches and retry this page on the next request.
                Err(_) if page_number > 0 => break,
                Err(error) => {
                    // A failed first fetch must leave the same cursor usable for a retry.
                    if let (Some(cursor), Some(position)) = (resume, from) {
                        self.searches.borrow_mut().pause(Scan { cursor, room: id.clone(), position, edits });
                    }
                    return Err(error::sdk(error));
                }
            };
            self.match_page(&room, &page.chunk, query, &mut edits, &mut items).await;
            let end = page.end.filter(|end| from.as_ref() != Some(end));
            from = end;
            if from.is_none() || items.len() >= ENOUGH {
                break;
            }
        }
        let next = from.map(|position| self.searches.borrow_mut().save(id, position, edits));
        Ok(Outcome::Messages(FoundMessages { items: items.into(), next }))
    }

    pub(crate) async fn load_pinned(&self, id: &RoomId) -> Result<Outcome> {
        let room = self.room(id)?;
        let pinned = room.load_pinned_events().await.map_err(error::sdk)?.unwrap_or_default();
        let mut items = self.resolve_messages(&room, pinned.iter().rev().take(MAX_PINNED)).await;
        items.sort_by_key(|item| std::cmp::Reverse(item.timestamp_ms));
        Ok(Outcome::Messages(FoundMessages { items: items.into(), next: None }))
    }

    pub(crate) async fn resolve_messages<'a>(
        &self,
        room: &SdkRoom,
        ids: impl Iterator<Item = &'a OwnedEventId>,
    ) -> Vec<FoundMessage> {
        if ids.size_hint().1 == Some(0) {
            return Vec::new();
        }
        if let Err(error) = room.sync_members().await {
            log::debug!("Members unavailable: {error}");
        }
        let mut items = Vec::with_capacity(ids.size_hint().0);
        // Resolve a few independent references concurrently, preserving the
        // user's saved order and limiting the load on slower homeservers.
        let lookups = futures_util::stream::iter(ids).map(|id| self.resolve_message(room, id)).buffered(4);
        futures_util::pin_mut!(lookups);
        while let Some(item) = lookups.next().await {
            if let Some(item) = item {
                items.push(item.message);
            }
        }
        items
    }

    pub(crate) async fn resolve_message(&self, room: &SdkRoom, id: &SdkEventId) -> Option<Resolved> {
        let replacements = Some(vec![RelationType::Replacement]);
        let (event, edits) = match room.load_or_fetch_event_with_relations(id, replacements, None).await {
            Ok(found) => found,
            Err(error) => {
                log::debug!("Referenced event unavailable: {error}");
                return None;
            }
        };
        let event = message_like(&event)?;
        let sender = event.sender().to_owned();
        if self.is_ignored(&sender) {
            return None;
        }
        let time = event.origin_server_ts().0.into();
        let mut thread = None;
        let mut mentions_me = false;
        let mut text = None;
        let content = if let Some(content) = unavailable(&event) {
            content
        } else if matches!(event, AnySyncMessageLikeEvent::Sticker(_)) {
            PreviewContent::Sticker
        } else if let Some(question) = poll_question(&event) {
            text = Some(question.to_owned());
            crate::polls::preview(question)
        } else if let Some(message) = text_message(event) {
            if let Some(Relation::Thread(relation)) = &message.content.relates_to {
                thread = Some(EventId::new(relation.event_id.as_str()));
            }
            if let Some(mentions) = &message.content.mentions {
                mentions_me = self.client.user_id().is_some_and(|me| mentions.user_ids.contains(me))
                    || (mentions.room
                        && room.power_levels_or_default().await.user_can_trigger_room_notification(&sender));
            }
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
            let kind = edited.as_ref().unwrap_or(&message.content.msgtype);
            text = Some(searchable(kind).into_owned());
            content_of(self, room, kind).await
        } else {
            PreviewContent::Other
        };
        let message = found(self, room, id, &sender, time, content).await;
        Some(Resolved { message, text, thread, mentions_me })
    }
}

#[cfg(test)]
mod tests {
    use super::{Edits, Searches, fold, has_link, unavailable};
    use salve_api::{PreviewContent, RoomId};

    #[test]
    fn a_deleted_encrypted_message_is_not_reported_as_undecryptable() {
        let event = serde_json::from_value(serde_json::json!({
            "type": "m.room.encrypted",
            "event_id": "$gone:example.org",
            "sender": "@alice:example.org",
            "origin_server_ts": 1,
            "content": {},
            "unsigned": { "redacted_because": {
                "type": "m.room.redaction",
                "event_id": "$redaction:example.org",
                "sender": "@alice:example.org",
                "origin_server_ts": 2,
                "redacts": "$gone:example.org",
                "content": { "redacts": "$gone:example.org" }
            } }
        }))
        .unwrap();
        assert!(matches!(unavailable(&event), Some(PreviewContent::Deleted)));
    }

    #[test]
    fn independent_searches_can_resume_once_only_in_their_room() {
        let mut scans = Searches::default();
        let room = RoomId::new("first");
        let other = RoomId::new("second");
        let first = scans.save(&room, "same-position".into(), Edits::new());
        let second = scans.save(&room, "same-position".into(), Edits::new());
        assert_ne!(first, second);
        assert!(scans.resume(&other, &first).is_err());
        let retry = scans.resume(&room, &first).unwrap();
        scans.pause(retry);
        assert_eq!(scans.resume(&room, &first).unwrap().position, "same-position");
        assert!(scans.resume(&room, &first).is_err());
        assert!(scans.resume(&room, &second).is_ok());
        for _ in 0..Searches::MAX_PENDING + 1 {
            scans.save(&room, "later".into(), Edits::new());
        }
        assert_eq!(scans.paused.len(), Searches::MAX_PENDING);
    }

    #[test]
    fn shared_links_require_visible_http_urls() {
        for message in [
            "Link https://example.org",
            "<http://example.org/a>",
            "[page](https://example.org/path)",
            "HTTPS://example.org",
        ] {
            assert!(has_link(message), "{message}");
        }
        for message in [
            "a@b.c",
            "javascript:alert(1)",
            "file://example.org",
            "http://",
            "https://:443",
            "matrix:u/test:test.example",
        ] {
            assert!(!has_link(message), "{message}");
        }
    }

    #[test]
    fn folding_ignores_case_and_accents() {
        assert_eq!(fold("AÇÃO é Ótima"), "acao e otima");
    }
}
