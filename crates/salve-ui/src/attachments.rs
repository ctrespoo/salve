//! Selected files belong to the original room and account until explicit send.
use super::*;

impl Salve {
    pub(super) fn attach_files(&mut self, room: Option<RoomId>, files: Vec<Upload>, cx: &mut App) {
        let Some(id) = room.filter(|id| self.room(id).is_some_and(|r| r.permissions.send)) else { return };
        if files.is_empty() {
            return;
        }
        let budget = AttachmentBudget::new(self.platform.kind());
        let fits = |first: &Option<Upload>, extra: &[Upload], mut budget: AttachmentBudget| {
            first
                .iter()
                .chain(extra)
                .chain(&files)
                .try_for_each(|file| budget.include(file.bytes.len() as u64))
        };
        if self.chat.as_ref() != Some(&id) || matches!(self.compose, Compose::Edit(..)) {
            let draft = if self.chat.as_ref() == Some(&id)
                && let Compose::Edit(_, prior) = &mut self.compose
            {
                prior.as_mut()
            } else {
                self.drafts.entry(id).or_default()
            };
            if let Err(kind) = fits(&draft.file, &draft.extra, budget) {
                self.error = Some(kind);
                return;
            }
            for f in files {
                if draft.file.is_none() { draft.file = Some(f) } else { draft.extra.push(f) }
            }
            return;
        }
        if let Err(kind) = fits(&self.attachment, &self.desk.extra, budget) {
            self.error = Some(kind);
            return;
        }
        for f in files {
            if self.attachment.is_none() { self.set_attachment(Some(f), cx) } else { self.desk.extra.push(f) }
        }
    }
    pub(super) fn drop_files(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Cx) {
        if !self.chat_visible() || !self.current().is_some_and(|r| r.permissions.send) {
            return;
        }
        let room = self.chat.clone();
        let task = self.platform.read_files(paths);
        let session = self.desk.session();
        cx.spawn(async move |this, cx| {
            let result = task.await;
            if session.strong_count() == 0 {
                return;
            }
            let _ = this.update(cx, |s, cx| {
                match result {
                    Ok(files) => s.attach_files(room, files, cx),
                    Err(f) => s.error = Some(f.kind),
                }
                cx.notify()
            });
        })
        .detach()
    }
}
