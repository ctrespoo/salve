//! Personal bookmarks are Matrix room account data. They only contain references.
//! Resolve the latest available message (including edits or redactions) on demand.

use crate::{
    error::{self, Result},
    manage::parse_event,
    session::Session,
};
use matrix_sdk::{
    Room,
    ruma::{
        OwnedEventId,
        api::{client::config::get_room_account_data, error::ErrorKind},
        events::macros::EventContent,
    },
};
use salve_api::{EventId, Failure, FailureKind, FoundMessages, Outcome, RoomId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

const TYPE: &str = "io.github.ctrespoo.salve.bookmarks";
const CAPACITY: usize = 200;
const PAGE: usize = 20;

#[derive(Clone, Default, Deserialize, Serialize, EventContent)]
#[ruma_event(type = "io.github.ctrespoo.salve.bookmarks", kind = RoomAccountData)]
pub(crate) struct BookmarksEventContent {
    events: Vec<OwnedEventId>,
}

impl BookmarksEventContent {
    fn update(&mut self, event: OwnedEventId, saved: bool) -> Result<bool> {
        let exists = self.events.contains(&event);
        if exists == saved {
            return Ok(false);
        }
        if saved {
            if self.events.len() >= CAPACITY {
                return Err(Failure::new(
                    FailureKind::BookmarkLimit { limit: CAPACITY },
                    "Bookmark limit reached",
                ));
            }
            self.events.insert(0, event);
        } else {
            self.events.retain(|current| current != &event);
        }
        Ok(true)
    }

    pub(crate) fn page(
        &self,
        from: Option<&str>,
        size: usize,
    ) -> Result<(&[OwnedEventId], Option<Arc<str>>)> {
        let start = match from {
            None => 0,
            Some(cursor) => self
                .events
                .iter()
                .position(|e| e.as_str() == cursor)
                .ok_or_else(|| error::not_found("Bookmark page changed"))?,
        };
        let end = (start + size).min(self.events.len());
        Ok((&self.events[start..end], self.events.get(end).map(|e| e.as_str().into())))
    }
}

pub(crate) async fn local(room: &Room) -> Result<BookmarksEventContent> {
    let raw = room.account_data_static::<BookmarksEventContent>().await.map_err(error::sdk)?;
    let Some(raw) = raw else { return Ok(BookmarksEventContent::default()) };
    let mut bookmarks = raw.deserialize().map_err(error::storage)?.content;
    bookmarks.events.truncate(CAPACITY);
    Ok(bookmarks)
}

/// Saved references for the chat list, newest choice first. Empty when they cannot be read,
/// so the list stays usable.
pub(crate) async fn snapshot(room: &Room) -> Arc<[EventId]> {
    match local(room).await {
        Ok(bookmarks) => bookmarks.events.iter().map(|event| EventId::new(event.as_str())).collect(),
        Err(failure) => {
            log::warn!(error:? = failure; "Could not read saved messages");
            Arc::default()
        }
    }
}

impl Session {
    pub(crate) async fn set_bookmarks(
        &self,
        id: &RoomId,
        events: &[EventId],
        saved: bool,
    ) -> Result<Outcome> {
        let room = self.room(id)?;
        if events.is_empty() || events.len() > salve_api::MAX_SELECTION {
            return Err(error::not_found("Invalid selection"));
        }
        let user = self.client.user_id().ok_or_else(|| error::not_found("Signed out"))?;
        let request =
            get_room_account_data::v3::Request::new(user.to_owned(), room.room_id().to_owned(), TYPE.into());
        // Serialize local read-modify-write operations, independently of the message
        // send queue. Read the latest value before writing, even when sync is delayed.
        let _turn = self.bookmark_updates.lock().await;
        let mut content: BookmarksEventContent = match self.client.send(request).await {
            Ok(response) => response.account_data.deserialize_as_unchecked().map_err(error::unexpected)?,
            Err(error) if error.client_api_error_kind() == Some(&ErrorKind::NotFound) => {
                BookmarksEventContent::default()
            }
            Err(error) => return Err(error::http(error)),
        };
        let mut changed = false;
        // Build a complete replacement first. A malformed ID or a full list
        // leaves every previous choice intact on the server.
        for event in events.iter().rev() {
            changed |= content.update(parse_event(event)?, saved)?;
        }
        if changed {
            room.set_account_data(content).await.map_err(error::sdk)?;
        }
        Ok(Outcome::Done)
    }

    pub(crate) async fn load_bookmarks(&self, id: &RoomId, from: Option<&str>) -> Result<Outcome> {
        let room = self.room(id)?;
        let bookmarks = local(&room).await?;
        let (page, next) = bookmarks.page(from, PAGE)?;
        let items = self.resolve_messages(&room, page.iter()).await;
        Ok(Outcome::Messages(FoundMessages { items: items.into(), next }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_are_idempotent_paged_and_never_evict_an_older_choice() {
        let mut list = BookmarksEventContent::default();
        let id = |n| OwnedEventId::try_from(format!("$event{n}")).unwrap();
        for i in 0..CAPACITY {
            assert!(list.update(id(i), true).unwrap());
            assert!(!list.update(id(i), true).unwrap());
        }
        assert!(matches!(
            list.update(id(CAPACITY), true).unwrap_err().kind,
            FailureKind::BookmarkLimit { .. }
        ));
        let (first, cursor) = list.page(None, PAGE).unwrap();
        assert_eq!(first.len(), PAGE);
        assert_eq!(first[0], id(CAPACITY - 1));
        let (next, _) = list.page(cursor.as_deref(), PAGE).unwrap();
        assert_eq!(next[0], id(CAPACITY - PAGE - 1));
        assert!(list.update(id(CAPACITY - PAGE - 1), false).unwrap());
        assert!(list.page(cursor.as_deref(), PAGE).is_err());
        assert!(!list.update(id(CAPACITY - PAGE - 1), false).unwrap());
        assert!(list.update(id(CAPACITY), true).unwrap());
        assert_eq!(list.events.last(), Some(&id(0)));
    }
}
