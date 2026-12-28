//! Shared content is grouped on the device, using normal room history.
//! The virtual list requests thumbnails only for visible rows.

use super::*;
use SharedFilter::{Files, Links, PhotosAndVideos, Voice};

impl Salve {
    pub(super) fn load_shared(&mut self, room: RoomId, filter: SharedFilter) {
        self.desk.query_id += 1;
        self.desk.result_error = None;
        self.desk.busy = true;
        self.request(
            Command::BrowseShared { room: room.clone(), filter, from: self.desk.next.clone() },
            Pending::Results(room, self.desk.query_id),
        );
    }

    pub(super) fn shared_panel(&self, mut panel: Div, filter: SharedFilter) -> Div {
        let t = self.t;
        let mut choices = col().gap_1().flex_none().p_3();
        for pair in [
            [(PhotosAndVideos, t.shared_media), (Files, t.files)],
            [(Voice, t.shared_voice), (Links, t.shared_links)],
        ] {
            let mut tabs = row().gap_1();
            for (section, label) in pair {
                tabs = tabs.child(
                    self.choice(label, filter == section, move |s, w, cx| {
                        if section != filter {
                            s.toggle_pane(Pane::Shared(section), w, cx);
                        }
                    })
                    .flex_1()
                    .px_1(),
                );
            }
            choices = choices.child(tabs);
        }
        panel = panel.child(choices);
        let columns = if filter == PhotosAndVideos { 2 } else { 1 };
        let rows = self.desk.results.len().div_ceil(columns);
        if rows > 0 {
            let weak = self.weak.clone();
            panel = panel.child(
                fill().px_3().child(
                    gpui_kit::uniform_list(format!("shared-{filter:?}"), rows, move |range, _, cx| {
                        let Some(view) = weak.upgrade() else { return vec![] };
                        let view = view.read(cx);
                        range
                            .map(|line| {
                                let mut items = row()
                                    .w_full()
                                    .gap_2()
                                    .h(px(if columns == 2 { 130. } else { 76. }))
                                    .pb_2();
                                for column in 0..columns {
                                    let i = line * columns + column;
                                    items = items.child(match view.desk.results.get(i) {
                                        Some(item) if filter == PhotosAndVideos => {
                                            view.shared_picture(i, item)
                                        }
                                        Some(item) => view.shared_row(i, item, filter),
                                        None => div().flex_1(),
                                    });
                                }
                                items
                            })
                            .collect()
                    })
                    .size_full(),
                ),
            );
        }
        let mut footer = col().px_3().pb_3().flex_none().gap_2();
        if self.desk.busy {
            if self.slow(|cmd| matches!(cmd, Command::BrowseShared { .. })) {
                footer = footer.child(self.hint(t.searching_history));
            }
        } else if let Some(kind) = self.desk.result_error {
            footer = footer.child(self.hint(self.failure(kind))).child(self.btn(
                "refresh-cw",
                t.retry,
                Self::more_results,
            ));
        } else if self.desk.next.is_some() {
            footer = footer.child(self.btn(
                "",
                if rows > 0 { t.load_more } else { t.shared_scan },
                Self::more_results,
            ));
        } else if rows == 0 {
            let title = match filter {
                PhotosAndVideos => t.no_shared_media,
                Files => t.no_shared_files,
                Voice => t.no_shared_voice,
                Links => t.no_shared_links,
            };
            footer = footer.child(self.hint(title));
        }
        panel.child(footer)
    }

    fn shared_picture(&self, index: usize, item: &FoundMessage) -> Div {
        let t = self.t;
        let p = self.p;
        let entry = col().flex_1().min_w_0().h_full();
        let Some(file) = item.attachment.as_ref() else {
            return entry.child(self.hint(self.preview_text(&item.content)));
        };
        let video = matches!(item.content, PreviewContent::Video);
        let open = Arc::clone(file);
        let event = item.event.clone();
        let mut preview = self
            .hit(format!("gallery-{index}"), if video { t.play } else { t.open_image }, move |s, w, cx| {
                if video {
                    s.open_video(&open);
                } else {
                    s.show(Dialog::Image(open.as_ref().clone()), w, cx);
                }
            })
            .w_full()
            .h(px(88.))
            .relative()
            .justify_center()
            .bg(rgb(p.panel))
            .overflow_hidden();
        if let Some(image) = file.thumbnail.as_ref().and_then(|key| self.picture(key)) {
            preview = preview.child(img(image).size_full().object_fit(ObjectFit::Cover).rounded(px(12.)));
        } else if !video {
            preview = preview.child(icon("image", 26., p.sub));
        }
        if video {
            preview = preview.child(
                center()
                    .absolute()
                    .gap_1()
                    .rounded_full()
                    .bg(rgb(INK))
                    .p_2()
                    .child(icon("play", 16., WHITE))
                    .when_some(file.duration_ms, |d, ms| d.child(label(chat::duration(ms), 12., WHITE))),
            );
        }
        entry.child(preview).child(
            self.hit(format!("gallery-jump-{index}"), t.go_to, move |s, _, _| s.jump(event.clone()))
                .h(px(32.))
                .w_full()
                .gap_1()
                .px_1()
                .child(label(self.when(item.timestamp_ms), 12., p.sub).truncate().flex_1())
                .child(icon("arrow-right", 15., p.accent)),
        )
    }

    fn shared_row(&self, index: usize, item: &FoundMessage, filter: SharedFilter) -> Div {
        let t = self.t;
        let p = self.p;
        let mut entry = row().gap_1().h_full().min_w_0().w_full().bg(rgb(p.panel)).rounded(px(12.)).px_1();
        let mut title = self.preview_text(&item.content);
        if let Some(file) = &item.attachment {
            let open = Arc::clone(file);
            let track =
                self.chat.as_ref().filter(|_| filter == Voice).map(|room| {
                    playback::Track::new(room, Some(&item.event), &item.sender, Arc::clone(file))
                });
            let voice = track.is_some();
            let (glyph, action) = if let Some(track) = &track {
                self.voice_status(track).0.control(t)
            } else {
                title = file.file_name.to_string();
                ("download", t.save_file)
            };
            entry = entry.child(
                self.tinted_tool(glyph, action, if voice { INK } else { p.accent }, move |s, _, _| {
                    if let Some(track) = &track {
                        s.control_voice(track, None);
                    } else {
                        s.request(Command::LoadMedia(open.id.clone()), Pending::Save(open.as_ref().clone()));
                    }
                })
                .id(format!("shared-action-{index}"))
                .when(voice, |d| d.bg(rgb(SUN)))
                .size(px(36.)),
            );
        } else if filter == Links {
            entry = entry.child(div().px_2().child(icon("link", 18., p.accent)));
        }
        let event = item.event.clone();
        entry.child(
            self.hit(format!("shared-jump-{index}"), t.go_to, move |s, _, _| s.jump(event.clone()))
                .h_full()
                .flex_1()
                .min_w_0()
                .gap_1()
                .px_1()
                .child(
                    fill().gap_1().child(bold(title, 14., p.fg).truncate()).child(
                        label(format!("{} · {}", item.sender.name, self.when(item.timestamp_ms)), 12., p.sub)
                            .truncate(),
                    ),
                )
                .child(icon("arrow-right", 16., p.accent)),
        )
    }
}
