use super::*;
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::io::Cursor;

pub(super) struct Draft {
    pub id: Option<BadgeId>,
    color: BadgeColor,
    image: BadgeImage,
    token: Rc<()>,
    preparing: bool,
    failed: bool,
    pub review: Option<Arc<CatalogChange>>,
}

const COLORS: [BadgeColor; 6] = [
    BadgeColor::Gold,
    BadgeColor::Coral,
    BadgeColor::Pink,
    BadgeColor::Violet,
    BadgeColor::Blue,
    BadgeColor::Green,
];

fn color(value: BadgeColor) -> u32 {
    match value {
        BadgeColor::Gold => 0xffca38,
        BadgeColor::Coral => 0xff906e,
        BadgeColor::Pink => 0xf5a3ce,
        BadgeColor::Violet => 0xbdaaff,
        BadgeColor::Blue => 0x83c8ff,
        BadgeColor::Green => 0x6cdeb3,
    }
}

// Only the cropped, static PNG is previewed and sent. Neither the original
// file nor its filename or metadata reaches the homeserver.
fn prepare(bytes: &[u8]) -> Option<Upload> {
    if bytes.len() > BadgeDesign::MAX_IMAGE_BYTES {
        return None;
    }
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    if !matches!(reader.format(), Some(image::ImageFormat::Png | image::ImageFormat::Jpeg)) {
        return None;
    }
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w.max(h) > 4096 || w.min(h) == 0 {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut pixels = DynamicImage::from_decoder(decoder).ok()?;
    pixels.apply_orientation(orientation);
    let side = w.min(h);
    let x = (pixels.width() - side) / 2;
    let y = (pixels.height() - side) / 2;
    let small = pixels.crop_imm(x, y, side, side).thumbnail(192, 192).to_rgba8();
    let mut png = Cursor::new(Vec::new());
    small.write_to(&mut png, image::ImageFormat::Png).ok()?;
    Some(Upload { bytes: png.into_inner().into(), mime: "image/png".into(), file_name: "badge.png".into() })
}

pub(super) fn choices(current: &Recognition) -> impl Iterator<Item = CommunityBadge> + '_ {
    current.catalog.iter().rev().map(|item| CommunityBadge::Custom(item.id)).chain(CommunityBadge::ALL)
}

fn emblem(shade: BadgeColor, picture: Option<Arc<Image>>, size: f32) -> Div {
    let side = size - 4.;
    center()
        .flex_none()
        .size(px(size))
        .rounded(px(size * 0.32))
        .bg(rgb(color(shade)))
        .when_some(picture, |d, image| {
            d.child(img(image).size(px(side)).object_fit(ObjectFit::Cover).rounded(px(side * 0.28)))
        })
}

impl Salve {
    pub(super) fn badge_icon(
        &self,
        name: &str,
        shade: BadgeColor,
        image: Option<Arc<Image>>,
        size: f32,
    ) -> Div {
        let empty = image.is_none();
        emblem(shade, image, size).when(empty, |d| {
            let first = name.chars().next().unwrap_or('✦').to_uppercase().next().unwrap_or('✦');
            d.child(bold(first.to_string(), size * 0.55, INK))
        })
    }

    pub(super) fn open_designer(&mut self, id: Option<BadgeId>, w: &mut Window, cx: &mut Cx) {
        let Some(current) = self.form.recognition.as_ref().and_then(|p| p.value.as_ref()) else { return };
        let old = id.and_then(|id| current.custom(id));
        self.set(Field::BadgeName, old.map_or("", |b| &b.design.name), w, cx);
        self.set(Field::BadgeDescription, old.map_or("", |b| &b.design.description), w, cx);
        let color = old.map_or(BadgeColor::Gold, |b| b.design.color);
        self.drop_preview(cx);
        self.recognition_mode(
            Mode::Design(Draft {
                id,
                color,
                image: BadgeImage::Keep,
                token: Rc::default(),
                preparing: false,
                failed: false,
                review: None,
            }),
            w,
            cx,
        );
        self.focus_field(Field::BadgeName, w, cx);
    }

    fn designer(&mut self) -> Option<&mut Draft> {
        match &mut self.form.recognition.as_mut()?.mode {
            Mode::Design(draft) if draft.review.is_none() => Some(draft),
            _ => None,
        }
    }

    pub(crate) fn badge_pick_failed(&mut self, token: &Rc<()>) {
        if let Some(draft) = self.designer().filter(|d| Rc::ptr_eq(token, &d.token)) {
            draft.failed = true;
        }
    }

    pub(crate) fn prepare_badge(&mut self, token: Rc<()>, file: Upload, cx: &mut Cx) {
        let Some(draft) = self.designer().filter(|d| Rc::ptr_eq(&token, &d.token)) else { return };
        draft.preparing = true;
        draft.failed = false;
        let job = cx.background_executor().spawn(async move { prepare(&file.bytes) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |s, cx| {
                let Some(draft) = s.designer().filter(|d| Rc::ptr_eq(&token, &d.token)) else { return };
                draft.preparing = false;
                if let Some(file) = result {
                    draft.image = BadgeImage::Replace(file.clone());
                    s.replace_preview(&file, cx);
                } else {
                    draft.failed = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn design(&self, draft: &Draft, cx: &App) -> BadgeDesign {
        BadgeDesign {
            name: self.value(Field::BadgeName, cx).trim().to_owned(),
            description: self.value(Field::BadgeDescription, cx).trim().to_owned(),
            color: draft.color,
        }
    }

    fn design_error(
        &self,
        current: &Recognition,
        draft: &Draft,
        design: &BadgeDesign,
    ) -> Option<&'static str> {
        if !design.valid() {
            return Some(self.t.badge_form_hint);
        }
        let name = design.name.to_lowercase();
        if current
            .catalog
            .iter()
            .any(|item| Some(item.id) != draft.id && item.design.name.to_lowercase() == name)
            || [self.t.badge_mentor, self.t.badge_artist, self.t.badge_organizer]
                .into_iter()
                .any(|reserved| reserved.to_lowercase() == name)
        {
            return Some(self.t.badge_duplicate);
        }
        None
    }

    pub(crate) fn preview_badge(&mut self, w: &mut Window, cx: &mut Cx) {
        let Some(Panel { value: Some(current), mode: Mode::Design(draft), .. }) =
            self.form.recognition.as_ref()
        else {
            return;
        };
        let design = self.design(draft, cx);
        if !draft.preparing && self.design_error(current, draft, &design).is_none() {
            let change = CatalogChange::Save { id: draft.id, design, image: draft.image.clone() };
            if let Some(draft) = self.designer() {
                draft.review = Some(Arc::new(change));
                self.layer.focus(w, cx);
            }
        }
    }

    fn draft_picture(&self, current: &Recognition, draft: &Draft) -> Option<Arc<Image>> {
        match draft.image {
            BadgeImage::Replace(_) => self.form.preview.clone(),
            BadgeImage::Remove => None,
            BadgeImage::Keep => current.custom(draft.id?)?.image.as_ref().and_then(|id| self.picture(id)),
        }
    }

    pub(super) fn design_view(&self, current: &Recognition, draft: &Draft, cx: &App) -> Div {
        let p = self.p;
        let t = self.t;
        let deleting = matches!(draft.review.as_deref(), Some(CatalogChange::Delete(_)));
        let old = draft.id.and_then(|id| current.custom(id));
        let design =
            if deleting && let Some(old) = old { old.design.clone() } else { self.design(draft, cx) };
        let picture = if deleting {
            old.and_then(|b| b.image.as_ref()).and_then(|id| self.picture(id))
        } else {
            self.draft_picture(current, draft)
        };
        let has_image = matches!(draft.image, BadgeImage::Replace(_))
            || (matches!(draft.image, BadgeImage::Keep) && old.is_some_and(|b| b.image.is_some()));
        let preview = row()
            .p_3()
            .gap_3()
            .rounded(px(14.))
            .bg(rgb(p.side))
            .child(self.badge_icon(&design.name, design.color, picture, 46.))
            .child(
                fill()
                    .min_w_0()
                    .child(
                        bold(
                            if design.name.is_empty() { t.name.to_owned() } else { design.name.clone() },
                            16.,
                            p.fg,
                        )
                        .truncate(),
                    )
                    .child(
                        label(
                            if design.description.is_empty() {
                                t.badge_description.to_owned()
                            } else {
                                design.description.clone()
                            },
                            13.,
                            p.sub,
                        )
                        .when(draft.review.is_none(), |d| d.truncate())
                        .when(draft.review.is_some(), |d| d.whitespace_normal()),
                    ),
            );
        if draft.review.is_some() {
            let warning = if deleting {
                t.badge_delete_hint
            } else if old.is_some() {
                t.badge_update_hint
            } else {
                t.badge_create_hint
            };
            let confirm = if deleting {
                self.danger("trash-2", t.badge_delete, Self::confirm_recognition)
            } else {
                self.primary("check", t.confirm, Self::confirm_recognition)
            };
            return col()
                .gap_3()
                .child(preview)
                .child(label(warning, 14., if deleting { p.bad } else { p.fg }).whitespace_normal())
                .child(self.hint(t.recognition_record).whitespace_normal())
                .when(matches!(draft.image, BadgeImage::Replace(_)) && !deleting, |d| {
                    d.child(self.hint(t.badge_image_hint).whitespace_normal())
                })
                .child(confirm);
        }
        let error = self.design_error(current, draft, &design);
        let field = |key, ic, title: &str, text: &str, max| {
            let used = text.chars().count();
            col()
                .gap_1()
                .child(row().child(bold(title.to_owned(), 14., p.fg)).child(space()).child(label(
                    format!("{used}/{max}"),
                    12.,
                    if used > max { p.bad } else { p.sub },
                )))
                .child(self.field(key, ic, ""))
        };
        let hues = [t.badge_gold, t.badge_coral, t.badge_pink, t.badge_violet, t.badge_blue, t.badge_green];
        let mut body = col()
            .gap_2()
            .child(preview)
            .child(field(Field::BadgeName, "type", t.name, &design.name, BadgeDesign::NAME))
            .child(field(
                Field::BadgeDescription,
                "file-text",
                t.badge_description,
                &design.description,
                BadgeDesign::DESCRIPTION,
            ))
            .child(bold(t.badge_color, 14., p.fg))
            .child(row().justify_between().children(COLORS.into_iter().zip(hues).map(|(shade, name)| {
                let selected = draft.color == shade;
                let button = self
                    .interactive(format!("badge-color-{name}"), name, move |s, _, _| {
                        if let Some(d) = s.designer() {
                            d.color = shade;
                        }
                    })
                    .size(px(34.))
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(color(shade)))
                    .when(selected, |d| d.child(icon("check", 20., INK)));
                self.with_tip(button, name.into())
            })));
        if draft.preparing {
            return body.child(self.hint(t.loading));
        }
        let choose = if has_image { t.badge_replace } else { t.badge_image };
        body = body.child(
            row()
                .gap_2()
                .child(
                    self.btn("image-plus", choose, |s, _, cx| {
                        if let Some(d) = s.designer() {
                            d.token = Rc::default();
                            let token = Rc::clone(&d.token);
                            s.pick(chat::Pick::Badge(token), cx);
                        }
                    })
                    .flex_1(),
                )
                .when(has_image, |d| {
                    d.child(self.tool("x", t.badge_remove, |s, _, cx| {
                        if let Some(d) = s.designer() {
                            d.image = BadgeImage::Remove;
                            d.failed = false;
                        }
                        s.drop_preview(cx);
                    }))
                }),
        );
        if draft.failed {
            body = body.child(label(t.badge_picture_error, 13., p.bad).whitespace_normal());
        }
        if let Some(reason) = error {
            body = body.child(
                label(
                    reason,
                    13.,
                    if design.name.is_empty() || design.description.is_empty() { p.sub } else { p.bad },
                )
                .whitespace_normal(),
            );
        } else {
            body = body.child(self.primary("arrow-right", t.recognition_review, Self::preview_badge));
        }
        body.when_some(draft.id, |d, id| {
            d.child(
                self.colored_btn("trash-2", t.badge_delete, p.bad, move |s, w, cx| {
                    if let Some(d) = s.designer() {
                        d.review = Some(Arc::new(CatalogChange::Delete(id)));
                        s.layer.focus(w, cx);
                    }
                })
                .bg(rgb(p.risk)),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_square_and_does_not_keep_source_metadata() {
        let mut source = Cursor::new(Vec::new());
        let pixels = image::RgbaImage::from_fn(480, 200, |x, _| {
            image::Rgba(if (128..352).contains(&x) { [20, 100, 255, 128] } else { [255, 0, 0, 255] })
        });
        pixels.write_to(&mut source, image::ImageFormat::Png).unwrap();
        let mut bytes = source.into_inner();
        bytes.extend_from_slice(b"PRIVATE_CAMERA_LABEL");
        let file = prepare(&bytes).unwrap();
        let output = image::load_from_memory(&file.bytes).unwrap().to_rgba8();
        assert_eq!(output.dimensions(), (192, 192));
        assert!(output.pixels().all(|p| p[2] == 255 && p[3] == 128));
        assert!(!file.bytes.windows(20).any(|v| v == b"PRIVATE_CAMERA_LABEL"));
        assert!(prepare(b"not a png").is_none());
        assert!(prepare(&vec![0; BadgeDesign::MAX_IMAGE_BYTES + 1]).is_none());
    }
}
