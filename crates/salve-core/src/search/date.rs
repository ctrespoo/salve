//! Timestamp lookups can land on room state, receipts, edits or reactions.
//! Resolve a nearby visible message before asking the UI to open the timeline.
use super::{Session, message_like, poll_question};
use crate::error::{self, Result};
use matrix_sdk::{
    RoomState,
    deserialized_responses::TimelineEvent,
    room::MessagesOptions,
    ruma::{
        MilliSecondsSinceUnixEpoch, UInt,
        api::client::room::get_event_by_timestamp::v1::Request,
        events::{AnySyncMessageLikeEvent, SyncMessageLikeEvent, room::message::Relation},
    },
};
use salve_api::{EventId, FailureKind, Outcome, RoomId};

const WINDOW: u32 = 64;
const EXTRA_PAGES: usize = 3;

impl Session {
    pub(crate) async fn find_by_date(&self, id: &RoomId, timestamp_ms: u64) -> Result<Outcome> {
        let room = self.room(id)?;
        if room.state() != RoomState::Joined {
            return Err(error::not_found("Date lookup requires a joined room"));
        }
        let start = MilliSecondsSinceUnixEpoch(
            UInt::try_from(timestamp_ms).map_err(|_| error::not_found("Invalid calendar timestamp"))?,
        );
        let request = Request::since(room.room_id().to_owned(), start);
        let anchor = match self.client.send(request).await {
            Ok(response) => response.event_id,
            Err(e) if error::http_kind(&e) == FailureKind::NotFound => return Ok(Outcome::MessageAt(None)),
            Err(e)
                if matches!(
                    e.client_api_error_kind(),
                    Some(matrix_sdk::ruma::api::error::ErrorKind::Unrecognized)
                ) =>
            {
                return Err(salve_api::Failure::new(
                    FailureKind::ProviderUnsupported,
                    "Date lookup is unavailable",
                ));
            }
            Err(e) => return Err(error::http(e)),
        };
        let visible = |event: &TimelineEvent| {
            let event = message_like(event)?;
            if event.origin_server_ts() < start || self.is_ignored(event.sender()) {
                return None;
            }
            match &event {
                AnySyncMessageLikeEvent::RoomMessage(SyncMessageLikeEvent::Original(m))
                    if !matches!(m.content.relates_to, Some(Relation::Replacement(_))) => {}
                AnySyncMessageLikeEvent::Sticker(SyncMessageLikeEvent::Original(_))
                | AnySyncMessageLikeEvent::RoomEncrypted(SyncMessageLikeEvent::Original(_)) => {}
                _ if poll_question(&event).is_some() => {}
                _ => return None,
            }
            Some(EventId::new(event.event_id().as_str()))
        };
        let context =
            room.event_with_context(&anchor, true, UInt::from(WINDOW), None).await.map_err(error::sdk)?;
        if let Some(id) = context.event.iter().chain(&context.events_after).find_map(visible) {
            return Ok(Outcome::MessageAt(Some(id)));
        }
        let mut next = context.next_batch_token;
        for _ in 0..EXTRA_PAGES {
            let Some(token) = next else { break };
            let mut options = MessagesOptions::forward();
            options.limit = UInt::from(WINDOW);
            options.from = Some(token.clone());
            let page = room.messages(options).await.map_err(error::sdk)?;
            if let Some(id) = page.chunk.iter().find_map(visible) {
                return Ok(Outcome::MessageAt(Some(id)));
            }
            next = page.end.filter(|end| end != &token);
        }
        Ok(Outcome::MessageAt(None))
    }
}
