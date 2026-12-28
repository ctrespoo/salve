//! A cross-room search is one bounded round of backwards pagination at a time.
//! Matrix receives ordinary history requests, never the search term.

use super::*;
use futures_util::{
    future::{AbortHandle, abortable},
    stream,
};
use matrix_sdk::RoomState;
use salve_api::{Failure, FailureKind, FindRequest, MatchPage, MessageMatch, SearchSource};
use std::collections::HashSet;

const PARALLEL: usize = 4;
const HISTORY_PAGE: u32 = 64;
const SAVED_PAGE: usize = 6;

#[derive(Default)]
pub(super) struct Finder {
    generation: u64,
    pending: Option<AbortHandle>,
    continuation: Option<Round>,
}

struct Round {
    query: String,
    source: SearchSource,
    rooms: VecDeque<RoomScan>,
    total: usize,
    checked: usize,
    unavailable: usize,
}

struct RoomScan {
    id: RoomId,
    from: Option<String>,
    // A replacement may occur on a newer page than its original.
    edits: Edits,
}

impl Finder {
    fn cancel(&mut self) {
        if let Some(task) = self.pending.take() {
            task.abort();
        }
        self.continuation = None;
    }

    fn start(&mut self, rooms: &[RoomId], text: &str, source: SearchSource) -> Result<Round> {
        self.cancel();
        let query = fold(text.trim());
        if query.is_empty() && source == SearchSource::History {
            return Err(error::not_found("Enter text to search history"));
        }
        let mut seen = HashSet::new();
        let rooms: VecDeque<_> = rooms
            .iter()
            .filter(|r| seen.insert(*r))
            .map(|id| RoomScan { id: id.clone(), from: None, edits: Edits::default() })
            .collect();
        Ok(Round { query, source, total: rooms.len(), rooms, checked: 0, unavailable: 0 })
    }

    fn resume(&mut self, token: u64) -> Result<Round> {
        if self.generation == token
            && let Some(scan) = self.continuation.take()
        {
            return Ok(scan);
        }
        Err(error::not_found("Message search expired"))
    }
}

impl Session {
    pub(crate) async fn find_messages(&self, request: FindRequest) -> Result<Outcome> {
        let mut scan = {
            let finder = &mut self.searches.borrow_mut().finder;
            match request {
                FindRequest::Start { rooms, text, source } => finder.start(&rooms, &text, source)?,
                FindRequest::Next(cursor) => finder.resume(cursor)?,
                FindRequest::Close => {
                    finder.cancel();
                    return Ok(Outcome::Done);
                }
            }
        };
        let (run, cancel) = abortable(scan.fetch(self));
        self.searches.borrow_mut().finder.pending = Some(cancel);
        let items = run.await.map_err(|_| Failure::new(FailureKind::Cancelled, "Message search closed"))?;
        let finder = &mut self.searches.borrow_mut().finder;
        finder.pending = None;
        finder.generation = finder.generation.wrapping_add(1);
        let mut page = MatchPage {
            items,
            checked: scan.checked,
            total: scan.total,
            unavailable: scan.unavailable,
            next: None,
        };
        if !scan.rooms.is_empty() {
            page.next = Some(finder.generation);
            finder.continuation = Some(scan);
        }
        Ok(Outcome::Matches(page))
    }
}

impl Round {
    async fn fetch(&mut self, session: &Session) -> Vec<MessageMatch> {
        let mut matches = Vec::new();
        let source = self.source;
        let query = &self.query;
        // Each queued room gets one turn before any room gets its second.
        // Put a hard limit on work even for an account with thousands of rooms.
        let count = self.rooms.len().min(PARALLEL);
        let mut batch = Vec::with_capacity(count);
        for job in self.rooms.drain(..count) {
            self.checked += usize::from(job.from.is_none());
            batch.push(job);
        }
        let mut pages = stream::iter(batch).map(|job| job.page(session, query, source)).buffered(PARALLEL);
        while let Some(result) = pages.next().await {
            let Ok((job, page)) = result else {
                self.unavailable += 1;
                continue;
            };
            matches.extend(page.into_iter().map(|message| MessageMatch { room: job.id.clone(), message }));
            if job.from.is_some() {
                self.rooms.push_back(job);
            }
        }
        matches.sort_by_key(|item| std::cmp::Reverse(item.message.timestamp_ms));
        matches
    }
}

impl RoomScan {
    async fn page(
        mut self,
        session: &Session,
        query: &str,
        source: SearchSource,
    ) -> Result<(Self, Vec<FoundMessage>)> {
        let room = session.room(&self.id)?;
        if room.state() != RoomState::Joined {
            return Err(error::not_found("Unknown conversation"));
        }
        let mut messages = Vec::new();
        match source {
            SearchSource::History => {
                let mut options = MessagesOptions::backward();
                options.from.clone_from(&self.from);
                options.limit = UInt::from(HISTORY_PAGE);
                let page = room.messages(options).await.map_err(error::sdk)?;
                session
                    .match_page(&room, &page.chunk, Query::Text(query), &mut self.edits, &mut messages)
                    .await;
                self.from = page.end.filter(|value| !value.is_empty() && Some(value) != self.from.as_ref());
            }
            SearchSource::Bookmarks => {
                let saved = crate::bookmarks::snapshot(&room).await;
                let start = match &self.from {
                    None => 0,
                    Some(cursor) => saved
                        .iter()
                        .position(|id| id.as_str() == cursor)
                        .ok_or_else(|| error::not_found("Saved messages changed"))?,
                };
                let end = (start + SAVED_PAGE).min(saved.len());
                for id in &saved[start..end] {
                    let event = crate::manage::parse_event(id)?;
                    let Some(value) = session.resolve_message(&room, &event).await else { continue };
                    let message = value.message;
                    if query.is_empty()
                        || matches!(&message.content,
                        PreviewContent::Text(value) | PreviewContent::File(value) if fold(value).contains(query))
                    {
                        messages.push(message);
                    }
                }
                self.from = saved.get(end).map(|id| id.as_str().to_owned());
            }
        }
        if room.state() != RoomState::Joined {
            return Err(error::not_found("Left conversation during search"));
        }
        Ok((self, messages))
    }
}
