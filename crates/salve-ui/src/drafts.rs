//! Persist unsent text and reply IDs on this device. File bytes, active edits
//! and mention metadata stay in memory. Restoring text never signals typing.

use super::*;

const SAVE_DELAY_MS: i64 = 450;

#[derive(Default)]
pub(super) struct Persistence {
    /// Rooms modified since the initial read began, even if now empty.
    loading: Option<std::collections::HashSet<RoomId>>,
    due: Option<i64>,
    /// Ignore the change emitted by setting an editor value programmatically.
    pub(super) prefilled: Option<SharedString>,
}

impl Persistence {
    fn touch(&mut self, id: &RoomId, now: i64) {
        if let Some(changed) = &mut self.loading {
            changed.insert(id.clone());
        }
        self.due = Some(now + SAVE_DELAY_MS);
    }

    pub(super) fn due(&self, now: i64) -> bool {
        self.due.is_some_and(|time| now >= time)
    }

    pub(super) fn ignore_change(&mut self, value: &str) -> bool {
        self.prefilled.take().is_some_and(|expected| expected.as_ref() == value)
    }
}

fn persisted(room: RoomId, mode: &Compose, text: &str) -> TextDraft {
    if let Compose::Edit(_, previous) = mode {
        return persisted(room, &previous.mode, &previous.text);
    }
    let text = if text.trim().is_empty() { "" } else { text };
    let reply_to = if text.is_empty() { None } else { mode.reply_id().cloned() };
    TextDraft { room, text: text.into(), reply_to }
}

impl Salve {
    pub(super) fn load_local_drafts(&mut self) {
        self.local_drafts.loading = Some(Default::default());
        self.request(Command::LoadTextDrafts, Pending::ReadDrafts);
    }

    pub(super) fn receive_drafts(&mut self, drafts: Vec<TextDraft>, w: &mut Window, cx: &mut Cx) {
        let Some(changed) = self.local_drafts.loading.take() else { return };
        for item in drafts {
            if changed.contains(&item.room) || item.text.is_empty() || self.drafts.contains_key(&item.room) {
                continue;
            }
            let draft = Draft {
                text: item.text.to_string().into(),
                mode: item.reply_to.map(Compose::RestoredReply).unwrap_or_default(),
                ..Default::default()
            };
            if self.chat.as_ref() == Some(&item.room) {
                if self.draft(cx).empty() && self.recorder.is_none() {
                    self.restore(draft, w, cx);
                }
            } else {
                self.drafts.insert(item.room, draft);
            }
        }
    }

    pub(super) fn draft_changed(&mut self) {
        if let Some(room) = &self.chat {
            self.local_drafts.touch(room, self.platform.now_ms());
        }
    }

    pub(super) fn flush_draft(&mut self, cx: &App) {
        if self.local_drafts.due.take().is_none() {
            return;
        }
        if let Some(room) = self.current().filter(|r| r.membership == Membership::Joined) {
            let text = self.composer.read(cx).value();
            let draft = persisted(room.id.clone(), &self.compose, &text);
            self.request(Command::SaveTextDraft(draft), Pending::WriteDraft);
        }
    }

    pub(super) fn save_inactive_draft(&self, room: &RoomId, draft: &Draft) {
        let value = persisted(room.clone(), &draft.mode, &draft.text);
        self.request(Command::SaveTextDraft(value), Pending::WriteDraft);
    }

    pub(super) fn resolve_reply(&mut self, timeline: &Timeline) {
        if let Compose::RestoredReply(event) = &self.compose
            && let Some(message) = timeline.items.iter().find_map(|item| match item {
                TimelineItem::Message(message) if message.event.as_ref() == Some(event) => Some(message),
                _ => None,
            })
        {
            self.compose = Compose::Reply(Arc::clone(message));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faster_input_and_clears_win_over_a_late_read() {
        let room = RoomId::new("one");
        let mut state = Persistence { loading: Some(Default::default()), ..Default::default() };
        state.touch(&room, 0);
        state.touch(&room, 300);
        assert!(!state.due(500));
        assert!(state.due(750));
        assert!(state.loading.unwrap().contains(&room));
    }

    #[test]
    fn a_restored_value_never_counts_as_live_typing() {
        let mut state = Persistence { prefilled: Some("draft".into()), ..Default::default() };
        assert!(state.ignore_change("draft"));
        assert!(!state.ignore_change("draft 2"));
        state.prefilled = Some("previous".into());
        assert!(!state.ignore_change("new text"));
    }

    #[test]
    fn only_nonempty_drafts_retain_a_reply_target() {
        let room = RoomId::new("one");
        let id = EventId::new("$target");
        let reply = Compose::RestoredReply(id.clone());
        let draft = persisted(room.clone(), &reply, "  Olá 🌊\n");
        assert_eq!(draft.reply_to.as_ref(), Some(&id));
        assert_eq!(&*draft.text, "  Olá 🌊\n");
        assert_eq!(persisted(room, &reply, " \n").reply_to, None);
    }
}
