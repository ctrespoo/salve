//! Send an original Salve illustration, a still from a photo, or a sticker
//! defined in Matrix state. Only the visible page requests pack thumbnails.
use super::*;
use gpui_kit::AssetSource;

#[derive(Default)]
pub(super) struct Picker {
    pub(super) packs: Arc<[StickerPack]>,
    selected: usize,
    page: usize,
}

impl Picker {
    fn switch(&mut self, forward: bool) {
        let count = self.packs.len() + 1;
        self.selected = (self.selected + if forward { 1 } else { count - 1 }) % count;
        self.page = 0;
    }
    pub(super) fn updated(&mut self, id: &StickerPackId, enabled: bool) {
        if let Some(pack) = Arc::make_mut(&mut self.packs).iter_mut().find(|p| p.id == *id) {
            pack.enabled_globally = enabled;
        }
    }
    fn current(&self) -> Option<&StickerPack> {
        self.selected.checked_sub(1).and_then(|i| self.packs.get(i))
    }
}

fn originals(t: &Texts) -> [(&'static str, &'static str); 8] {
    [
        ("stickers/love.png", t.sticker_love),
        ("stickers/laugh.png", t.sticker_laugh),
        ("stickers/cool.png", t.sticker_cool),
        ("stickers/coffee.png", t.sticker_coffee),
        ("stickers/surprise.png", t.sticker_surprise),
        ("stickers/party.png", t.sticker_party),
        ("stickers/sleep.png", t.sticker_sleep),
        ("stickers/hug.png", t.sticker_hug),
    ]
}

impl Salve {
    fn post_sticker(&mut self, source: StickerSource, w: &mut Window, cx: &mut Cx) {
        let Some(Dialog::Stickers(id)) = &self.dialog else { return };
        if self.chat.as_ref() != Some(id) || matches!(self.compose, Compose::Edit(..)) {
            return;
        }
        self.submit_form(
            Command::SendSticker { room: id.clone(), source, reply_to: self.compose.reply_id().cloned() },
            w,
            cx,
        );
    }

    pub(super) fn post_sticker_image(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(file) = self.form.photo.clone() else { return };
        let text = self.value(Field::StickerDescription, cx);
        let description = if text.trim().is_empty() { self.t.sticker } else { text.trim() };
        self.post_sticker(StickerSource::Image { file, description: description.into() }, w, cx);
    }

    fn original_sticker(&self, path: &'static str, title: &'static str, side: f32) -> Button {
        let size = if self.dense { "dense" } else { "small" };
        let thumbnail = SharedString::from(format!("{size}/{path}"));
        let picker = self
            .hit(path, title, move |s, w, cx| {
                if let Ok(Some(bytes)) = crate::assets::Assets.load(&format!("full/{path}")) {
                    let file = Upload {
                        file_name: "salve.png".into(),
                        mime: "image/png".into(),
                        bytes: bytes.as_ref().into(),
                    };
                    s.post_sticker(StickerSource::Image { file, description: title.into() }, w, cx);
                } else {
                    s.error = Some(FailureKind::InvalidSticker);
                }
            })
            .size(px(side))
            .justify_center()
            .p_1()
            .child(img(thumbnail).size_full().object_fit(ObjectFit::Contain));
        self.with_tip(picker, title.into())
    }

    fn room_sticker(&self, pack: &StickerPack, item: &PackSticker, side: f32) -> Button {
        let title = item.description.to_string();
        let id = format!("sticker-{}-{}", pack.id.key, item.shortcode);
        let preview = self.picture(&item.preview);
        let selected = item.clone();
        let key = pack.id.clone();
        let ready = preview.is_some();
        let picker = self
            .hit(id, title.clone(), move |s, w, cx| {
                if ready {
                    s.post_sticker(StickerSource::Pack { pack: key.clone(), item: selected.clone() }, w, cx);
                } else if s.media.failed.contains(&selected.preview) {
                    s.media.failed.remove(&selected.preview);
                    s.picture(&selected.preview);
                }
            })
            .size(px(side))
            .justify_center()
            .p_1()
            .map(|d| match preview {
                Some(image) => d.child(self.upload_image(&image)),
                None if self.media.failed.contains(&item.preview) => {
                    d.child(icon("refresh-cw", 21., self.p.sub))
                }
                None => d.child(icon("loader-circle", 19., self.p.sub)),
            });
        self.with_tip(picker, title.into())
    }

    pub(super) fn sticker_picker(&self, id: &RoomId) -> Div {
        let t = self.t;
        let p = self.p;
        if let Some(image) = &self.form.preview {
            return col()
                .gap_3()
                .child(center().h(px(180.)).rounded(px(16.)).bg(rgb(p.panel)).child(self.upload_image(image)))
                .child(self.field(Field::StickerDescription, "type", t.sticker_name))
                .child(self.hint(t.sticker_prepare))
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .justify_end()
                        .child(self.btn("arrow-left", t.back, |s, w, cx| {
                            s.error = None;
                            s.form.photo = None;
                            if let Some(old) = s.form.preview.take() {
                                old.remove_asset(cx);
                            }
                            s.set(Field::StickerDescription, "", w, cx);
                        }))
                        .child(self.primary("send-horizontal", t.sticker_send, Self::post_sticker_image)),
                );
        }
        let picker = &self.form.stickers;
        let current = picker.current();
        let title = current.map_or("Salve", |pack| pack.title.as_deref().unwrap_or(t.sticker_pack));
        let mut d = col().gap_3();
        let many = !picker.packs.is_empty();
        let head = row()
            .gap_2()
            .when(many, |d| {
                d.child(
                    self.tool("chevron-left", t.sticker_previous, |s, _, _| s.form.stickers.switch(false)),
                )
            })
            .child(bold(title.to_owned(), 16., p.fg).flex_1().min_w_0().truncate())
            .when(many, |d| {
                d.child(self.hint(format!("{} / {}", picker.selected + 1, picker.packs.len() + 1)))
                    .child(self.tool("chevron-right", t.sticker_next, |s, _, _| s.form.stickers.switch(true)))
            });
        d = d.child(head);
        let width = self.width.min(526.) - if self.small() { 66. } else { 94. };
        let cols = if width < 320. { 3 } else { 4 };
        let side = (width / cols as f32 - 4.).clamp(46., 104.);
        let mut grid = col().gap_1().p_1().bg(rgb(p.panel)).rounded(px(16.));
        if let Some(pack) = current {
            let page = cols * 3;
            let current = picker.page.min(pack.items.len().saturating_sub(1) / page);
            let start = current * page;
            let end = (start + page).min(pack.items.len());
            let items = pack.items.get(start..end).unwrap_or_default();
            for chunk in items.chunks(cols) {
                grid = grid.child(
                    row()
                        .flex_none()
                        .gap_1()
                        .children(chunk.iter().map(|item| self.room_sticker(pack, item, side))),
                );
            }
            d = d.child(grid);
            if pack.items.len() > page {
                d = d.child(
                    row()
                        .gap_2()
                        .when(start > 0, |d| {
                            d.child(self.tool("arrow-left", t.back, move |s, _, _| {
                                s.form.stickers.page = current.saturating_sub(1)
                            }))
                        })
                        .child(space())
                        .child(self.hint(format!("{}–{} / {}", start + 1, end, pack.items.len())))
                        .child(space())
                        .when(end < pack.items.len(), |d| {
                            d.child(self.tool("arrow-right", t.load_more, move |s, _, _| {
                                s.form.stickers.page = current + 1
                            }))
                        }),
                );
            }
            if let Some(credit) = &pack.attribution {
                d = d.child(self.hint(credit.to_string()));
            }
            let command = Command::SetStickerPackEnabled {
                room: id.clone(),
                pack: pack.id.clone(),
                enabled: !pack.enabled_globally,
            };
            d = d.child(
                self.btn(
                    if pack.enabled_globally { "check" } else { "plus" },
                    if pack.enabled_globally { t.sticker_local } else { t.sticker_global },
                    move |s, w, cx| s.submit_form(command.clone(), w, cx),
                )
                .self_start(),
            );
        } else {
            for chunk in originals(t).chunks(cols) {
                grid =
                    grid.child(row().flex_none().justify_center().gap_1().children(
                        chunk.iter().map(|&(path, title)| self.original_sticker(path, title, side)),
                    ));
            }
            d = d.child(grid);
        }
        let room = id.clone();
        d.child(
            row()
                .gap_2()
                .flex_wrap()
                .child(self.btn("image-plus", t.sticker_image, move |s, _, cx| {
                    s.pick(chat::Pick::Sticker(room.clone()), cx)
                }))
                .child(space())
                .when(self.width >= 380., |d| d.child(self.btn("smile", t.emoji, show(Dialog::Emoji))))
                .when(self.width < 380., |d| d.child(self.tool("smile", t.emoji, show(Dialog::Emoji)))),
        )
        .when(self.saving(), |d| d.child(self.hint(t.waiting_server)))
    }
}
