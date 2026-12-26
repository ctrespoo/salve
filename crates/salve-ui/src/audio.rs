use super::*;
pub(super) const SPEEDS: [f32; 3] = [1., 1.5, 2.];
impl Salve {
    pub(super) fn attach_files(&mut self, room: Option<RoomId>, files: Vec<Upload>, cx: &mut App) {
        let Some(id) = room else { return };
        if self.chat.as_ref() != Some(&id) || matches!(self.compose, Compose::Edit(..)) {
            let draft = if self.chat.as_ref() == Some(&id)
                && let Compose::Edit(_, prior) = &mut self.compose
            {
                prior.as_mut()
            } else {
                self.drafts.entry(id).or_default()
            };
            for f in files {
                if draft.file.is_none() { draft.file = Some(f) } else { draft.extra.push(f) }
            }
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
        cx.spawn(async move |this, cx| {
            let result = task.await;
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
    pub(super) fn suspend_recording(&mut self) {
        if let Some(rec) = &self.recorder
            && (!self.chat_visible() || self.desk.recording != self.chat)
        {
            if !rec.paused() {
                rec.pause()
            }
            self.stop_preview()
        }
    }
    pub(super) fn send_recording(&mut self, id: RoomId, rec: Recording, reply: Option<MessageId>) {
        if self.chat.as_ref() == Some(&id) {
            self.follow_send()
        }
        self.request(
            Command::SendVoice { room: id.clone(), recording: rec.clone(), reply_to: reply.clone() },
            Pending::Voice(id, rec, reply),
        )
    }
    pub(super) fn stop_preview(&mut self) {
        self.desk.preview_seq += 1;
        if self.platform.player().status().is_some_and(|s| &*s.id == "salve-preview") {
            self.platform.player().pause()
        }
    }
    pub(super) fn recording_tools(&self) -> Div {
        let t = self.t;
        let Some(rec) = &self.recorder else { return div() };
        let paused = rec.paused();
        let playing = self.platform.player().status().is_some_and(|v| &*v.id == "salve-preview" && v.playing);
        row()
            .gap_1()
            .child(self.tool(
                if paused { "mic" } else { "pause" },
                if paused { t.resume } else { t.pause },
                move |s, _, _| {
                    s.stop_preview();
                    if let Some(v) = &s.recorder {
                        if paused { v.resume() } else { v.pause() }
                    }
                },
            ))
            .when(paused, |d| {
                d.child(
                    self.tool(
                        if playing { "pause" } else { "play" },
                        if playing { t.pause } else { t.play },
                        move |s, _, cx| {
                            s.stop_preview();
                            if playing {
                                return;
                            }
                            let Some(rec) = &s.recorder else { return };
                            let task = rec.preview();
                            let seq = s.desk.preview_seq;
                            cx.spawn(async move |this, cx| {
                                let result = task.await;
                                let _ = this.update(cx, |s, cx| {
                                    if s.desk.preview_seq != seq || !s.chat_visible() {
                                        return;
                                    }
                                    match result {
                                        Ok(rec) => s.platform.player().play_audio(
                                            "salve-preview",
                                            &rec.audio.mime,
                                            rec.audio.bytes,
                                            0,
                                        ),
                                        Err(f) => s.error = Some(f.kind),
                                    }
                                    cx.notify()
                                });
                            })
                            .detach()
                        },
                    )
                    .id("preview-voice"),
                )
            })
    }
}
