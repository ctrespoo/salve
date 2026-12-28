//! Unsent text belongs to the SDK's local composer store. Reading a draft must
//! never open a timeline, contact another device or trigger a typing notice.

use crate::{
    error::{self, Result},
    manage::parse_event,
    session::Session,
};
use futures_util::StreamExt;
use matrix_sdk::{ComposerDraft, ComposerDraftType, Room, RoomState};
use salve_api::{EventId, Failure, FailureKind, Outcome, RoomId, TextDraft};

async fn read(room: Room) -> Result<Option<TextDraft>> {
    let Some(draft) = room.load_composer_draft(None).await.map_err(error::storage)? else {
        return Ok(None);
    };
    if draft.plain_text.is_empty() || !draft.attachments.is_empty() {
        return Ok(None);
    }
    let reply_to = match draft.draft_type {
        ComposerDraftType::NewMessage => None,
        ComposerDraftType::Reply { event_id } => Some(EventId::new(event_id.as_str())),
        // A pending edit must never silently become a new post.
        ComposerDraftType::Edit { .. } => return Ok(None),
    };
    Ok(Some(TextDraft {
        room: RoomId::new(room.room_id().as_str()),
        text: draft.plain_text.into(),
        reply_to,
    }))
}

impl Session {
    /// Load once per session, with bounded parallel reads on devices that have
    /// many rooms. A corrupt entry must not hide every other draft.
    pub(crate) async fn load_text_drafts(&self) -> Result<Outcome> {
        let reads = futures_util::stream::iter(self.client.joined_rooms()).map(read).buffer_unordered(4);
        futures_util::pin_mut!(reads);
        let mut drafts = Vec::new();
        let mut failed = false;
        while let Some(value) = reads.next().await {
            match value {
                Ok(Some(draft)) => drafts.push(draft),
                Ok(None) => {}
                Err(_) => {
                    failed = true;
                    log::warn!("Could not read a local draft");
                }
            }
        }
        if failed && drafts.is_empty() {
            return Err(Failure::new(FailureKind::Storage, "Local drafts unavailable"));
        }
        Ok(Outcome::TextDrafts(drafts))
    }

    pub(crate) async fn save_text_draft(&self, draft: TextDraft) -> Result<Outcome> {
        // Serialise only local writes so a delayed save cannot undo a clear.
        let _order = self.draft_updates.lock().await;
        let room = self.room(&draft.room)?;
        if room.state() != RoomState::Joined {
            return Err(error::not_found("Draft room is no longer joined"));
        }
        if draft.text.is_empty() {
            room.clear_composer_draft(None).await.map_err(error::storage)?;
        } else {
            let draft_type = match &draft.reply_to {
                Some(id) => ComposerDraftType::Reply { event_id: parse_event(id)? },
                None => ComposerDraftType::NewMessage,
            };
            let value = ComposerDraft {
                plain_text: draft.text.to_string(),
                html_text: None,
                draft_type,
                attachments: Vec::new(),
            };
            room.save_composer_draft(value, None).await.map_err(error::storage)?;
        }
        Ok(Outcome::Done)
    }
}
