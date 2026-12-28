//! Browse recent notifications without sending any read markers.

use crate::{
    error::{self, Result},
    session::Session,
};
use futures_util::{StreamExt, stream};
use matrix_sdk::{
    RoomState,
    ruma::{UInt, api::client::push::get_notifications, events::AnySyncTimelineEvent, push::Action},
};
use salve_api::{ActivityItem, ActivityPage, Outcome, PreviewContent, RoomId};
use std::{collections::HashSet, sync::Arc};

const PAGE: u32 = 16;
const PARALLEL: usize = 4;

impl Session {
    pub(crate) async fn activity(&self, from: Option<Arc<str>>) -> Result<Outcome> {
        let mut request = get_notifications::v3::Request::new();
        request.from = from.as_deref().map(str::to_owned);
        request.limit = Some(UInt::from(PAGE));
        // Filtering after decryption preserves direct mentions in encrypted
        // messages when the provider could only see an encrypted envelope.
        let page = self.client.send(request).await.map_err(error::http)?;
        let mut seen = HashSet::new();
        let records = page.notifications.into_iter().take(PAGE as usize).filter_map(|notification| {
            let room = self.client.get_room(&notification.room_id)?;
            if room.state() != RoomState::Joined {
                return None;
            }
            let AnySyncTimelineEvent::MessageLike(event) = notification.event.deserialize().ok()? else {
                return None;
            };
            if self.is_ignored(event.sender())
                || self.client.user_id() == Some(event.sender())
                || !seen.insert((notification.room_id, event.event_id().to_owned()))
            {
                return None;
            }
            let highlighted = notification.actions.iter().any(Action::is_highlight);
            Some((room, event.event_id().to_owned(), highlighted, notification.read))
        });
        let results = stream::iter(records)
            .map(|(room, event, highlighted, read)| async move {
                // Re-resolve by room and event ID. Match the same edit, deletion and
                // decryption behavior as saved messages.
                let value = self.resolve_message(&room, &event).await?;
                if room.state() != RoomState::Joined || matches!(value.message.content, PreviewContent::Other)
                {
                    return None;
                }
                Some(ActivityItem {
                    room: RoomId::new(room.room_id().as_str()),
                    message: value.message,
                    highlighted: highlighted || value.mentions_me,
                    read,
                    thread: value.thread,
                })
            })
            .buffered(PARALLEL);
        futures_util::pin_mut!(results);
        let mut items = Vec::with_capacity(PAGE as usize);
        while let Some(value) = results.next().await {
            if let Some(item) = value {
                items.push(item);
            }
        }
        let next =
            page.next_token.filter(|v| !v.is_empty() && Some(v.as_str()) != from.as_deref()).map(Into::into);
        Ok(Outcome::Activity(ActivityPage { items: items.into(), next }))
    }
}
