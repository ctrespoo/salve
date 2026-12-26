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
    fn play_preview(&mut self, from: u64, cx: &mut Cx) {
        self.stop_preview();
        let Some(rec) = &self.recorder else { return };
        let task = rec.preview();
        let seq = self.desk.preview_seq;
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |s, cx| {
                if s.desk.preview_seq != seq || !s.chat_visible() {
                    return;
                }
                match result {
                    Ok(rec) => {
                        let player = s.platform.player();
                        player.set_speed(1.);
                        player.play_audio("salve-preview", &rec.audio.mime, rec.audio.bytes, from)
                    }
                    Err(f) => s.error = Some(f.kind),
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub(super) fn recording_wave(&self, total: u64, paused: bool) -> Div {
        let position = self
            .platform
            .player()
            .status()
            .filter(|s| paused && s.id.as_ref() == "salve-preview")
            .map(|s| s.position_ms.min(total));
        let bars = if self.small() {
            25
        } else if self.width < 1080. {
            45
        } else {
            84
        };
        let mut wave = row().min_w_0().flex_1().overflow_hidden().h(px(36.)).gap(px(2.));
        for i in 0..bars {
            let levels = &self.desk.levels;
            let start = i * levels.len() / bars;
            let end = ((i + 1) * levels.len() / bars).max(start + 1).min(levels.len());
            let level = levels[start..end].iter().copied().fold(0., f32::max);
            let active = position.map_or(level > 0., |pos| pos * bars as u64 > total * i as u64);
            wave = wave.child(div().flex_1().rounded_full().h(px(4. + level * 23.)).bg(rgb(if active {
                self.p.accent
            } else {
                self.p.edge
            })))
        }
        if paused {
            let bounds = Rc::new(Cell::new((0., 1.)));
            let area = bounds.clone();
            let weak = self.weak.clone();
            wave = wave
                .relative()
                .cursor_pointer()
                .child(
                    canvas(
                        move |b, _, _| area.set((f32::from(b.left()), f32::from(b.size.width))),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .inset_0()
                    .size_full(),
                )
                .on_mouse_down(gpui_kit::MouseButton::Left, move |e, _, cx| {
                    let (left, width) = bounds.get();
                    let at = ((f32::from(e.position.x) - left) / width).clamp(0., 1.);
                    let _ = weak.update(cx, |s, cx| s.play_preview((total as f32 * at) as u64, cx));
                });
        }
        let time = if paused && !self.small() {
            format!("{} / {}", chat::duration(position.unwrap_or(0)), chat::duration(total))
        } else {
            chat::duration(position.unwrap_or(total))
        };
        row().flex_1().min_w_0().gap_2().child(bold(time, 13., self.p.fg)).child(wave)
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
                            if playing {
                                s.stop_preview()
                            } else {
                                let from = s
                                    .platform
                                    .player()
                                    .status()
                                    .filter(|status| {
                                        status.id.as_ref() == "salve-preview"
                                            && s.recorder
                                                .as_ref()
                                                .is_some_and(|r| status.position_ms < r.elapsed_ms())
                                    })
                                    .map_or(0, |s| s.position_ms);
                                s.play_preview(from, cx)
                            }
                        },
                    )
                    .id("preview-voice"),
                )
            })
    }
}
