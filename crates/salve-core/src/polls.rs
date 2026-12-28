//! Matrix polls using the MSC3381 event family supported by matrix-sdk-ui.
//! Only the SDK compiles responses, including changes, redactions and the end time.

use crate::{
    actor::Ctx,
    error::{self, Result},
    manage::{parse_event, parse_room},
    queue,
    session::Session,
};
use matrix_sdk::ruma::{
    OwnedEventId, UInt, UserId,
    events::poll::{
        start::PollKind,
        unstable_end::UnstablePollEndEventContent,
        unstable_response::UnstablePollResponseEventContent,
        unstable_start::{
            NewUnstablePollStartEventContent, UnstablePollAnswer, UnstablePollAnswers,
            UnstablePollStartContentBlock, UnstablePollStartEventContent,
        },
    },
};
use matrix_sdk_ui::timeline::PollResult;
use salve_api::{EventId, Failure, FailureKind, NewPoll, Outcome, Poll, PollOption, PreviewContent, RoomId};
use std::{collections::HashSet, rc::Rc, sync::Arc};

pub(crate) fn preview(question: &str) -> PreviewContent {
    PreviewContent::Text(format!("📊 {question}").into())
}

pub(crate) fn snapshot(result: PollResult, me: Option<&UserId>) -> Option<Poll> {
    let closed = result.end_time.is_some();
    let disclose = closed || matches!(result.kind, PollKind::Disclosed);
    let mut options = Vec::with_capacity(result.answers.len());
    let mut participants = HashSet::new();
    let limit = usize::try_from(result.max_selections).unwrap_or(usize::MAX).min(result.answers.len());
    if limit == 0 || result.question.trim().is_empty() {
        return None;
    }
    for option in result.answers {
        if option.id.is_empty()
            || option.text.trim().is_empty()
            || options.iter().any(|o: &PollOption| o.id.as_ref() == option.id)
        {
            return None;
        }
        let users = result.votes.get(&option.id);
        let selected = users.is_some_and(|users| users.iter().any(|user| Some(user.as_ref()) == me));
        let votes = disclose.then(|| {
            let users = users.map_or(&[][..], Vec::as_slice);
            participants.extend(users);
            u32::try_from(users.len()).unwrap_or(u32::MAX)
        });
        options.push(PollOption { id: option.id.into(), text: option.text.into(), selected, votes });
    }
    Some(Poll {
        question: result.question.into(),
        options: options.into(),
        max_selections: limit,
        closed,
        voters: disclose.then(|| u32::try_from(participants.len()).unwrap_or(u32::MAX)),
    })
}

fn start_content(poll: NewPoll) -> Result<UnstablePollStartEventContent> {
    poll.validate().map_err(|e| error::unexpected(format!("Invalid poll: {e:?}")))?;
    let question = poll.question.trim();
    let mut fallback = question.to_owned();
    let mut answers = Vec::with_capacity(poll.options.len());
    for (index, text) in poll.options.iter().enumerate() {
        let id = (index + 1).to_string();
        fallback.push('\n');
        fallback.push_str(&id);
        fallback.push_str(". ");
        fallback.push_str(text.trim());
        answers.push(UnstablePollAnswer::new(id, text.trim()));
    }
    let answers = UnstablePollAnswers::try_from(answers).map_err(error::unexpected)?;
    let mut block = UnstablePollStartContentBlock::new(question, answers);
    block.kind = if poll.hide_results { PollKind::Undisclosed } else { PollKind::Disclosed };
    if poll.multiple {
        block.max_selections = UInt::try_from(poll.options.len()).map_err(error::unexpected)?;
    }
    Ok(UnstablePollStartEventContent::New(NewUnstablePollStartEventContent::plain_text(fallback, block)))
}

impl Session {
    pub(crate) async fn create_poll(
        self: &Rc<Self>,
        ctx: &Ctx,
        room: &RoomId,
        poll: NewPoll,
    ) -> Result<Outcome> {
        let content = start_content(poll)?;
        let _order = self.send_order.lock().await;
        let target = self.writable_room(room)?;
        queue::check_open(&target).await?;
        self.show_latest(ctx, room).await?;
        let shown = self.shown(room)?;
        target.send_queue().send(content.into()).await.map_err(error::unexpected)?;
        shown.wait().await;
        Ok(Outcome::Done)
    }

    async fn active_poll(&self, room: &RoomId, event: &EventId) -> Result<(OwnedEventId, Poll, bool)> {
        let event = parse_event(event)?;
        let mut item = self.open(room).await?.item_by_event_id(&event).await;
        if item.is_none()
            && let Some(thread) = self.thread_timeline(&parse_room(room)?)
        {
            item = thread.item_by_event_id(&event).await;
        }
        let item = item.ok_or_else(|| error::not_found(&event))?;
        let poll = item
            .content()
            .as_poll()
            .and_then(|state| snapshot(state.results(), self.client.user_id()))
            .filter(|poll| !poll.closed)
            .ok_or_else(|| error::not_found(&event))?;
        Ok((event, poll, item.is_own()))
    }

    pub(crate) async fn vote(&self, room: &RoomId, event: &EventId, answers: &[Arc<str>]) -> Result<Outcome> {
        let (event, poll, _) = self.active_poll(room, event).await?;
        if !poll.accepts(answers) {
            return Err(error::unexpected("Invalid poll selection"));
        }
        // A vote depends on the poll still being open. Send it online, without
        // leaving a stale response queued for a future reconnection.
        let answers = answers.iter().map(ToString::to_string).collect();
        let content = UnstablePollResponseEventContent::new(answers, event);
        self.writable_room(room)?.send(content).await.map_err(error::sdk)?;
        Ok(Outcome::Done)
    }

    pub(crate) async fn end_poll(&self, room: &RoomId, event: &EventId, fallback: &str) -> Result<Outcome> {
        let (event, _, author) = self.active_poll(room, event).await?;
        if !author {
            return Err(Failure::new(FailureKind::PermissionDenied, "Only the author can close this poll"));
        }
        let content = UnstablePollEndEventContent::new(fallback, event);
        self.writable_room(room)?.send(content).await.map_err(error::sdk)?;
        Ok(Outcome::Done)
    }
}
