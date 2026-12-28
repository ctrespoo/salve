//! Optional local still-photo export. The source never leaves the device during preparation.
use super::*;
use image::{DynamicImage, ImageDecoder as _, ImageReader, codecs::jpeg::JpegEncoder};
use std::io::Cursor;

const MAX_SIDE: u32 = 2560;
const MAX_PIXELS: u64 = 32_000_000;

#[derive(Default)]
pub(super) enum CopyState {
    #[default]
    Original,
    Preparing(Rc<()>),
    Selected(Upload),
    Failed,
}

/// Re-encode only oriented pixels. A generic name avoids leaking the source
/// path or a timestamp embedded in a camera's default filename.
fn still(bytes: &[u8]) -> Option<Upload> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut output = DynamicImage::from_decoder(decoder).ok()?;
    output.apply_orientation(orientation);
    if output.width().max(output.height()) > MAX_SIDE {
        output = output.thumbnail(MAX_SIDE, MAX_SIDE);
    }
    let mut encoded = Vec::new();
    let (name, mime) = if output.color().has_alpha() {
        output.write_to(&mut Cursor::new(&mut encoded), image::ImageFormat::Png).ok()?;
        ("salve.png", "image/png")
    } else {
        let rgb = output.into_rgb8();
        JpegEncoder::new_with_quality(&mut encoded, 90)
            .encode(&rgb, rgb.width(), rgb.height(), image::ExtendedColorType::Rgb8)
            .ok()?;
        ("salve.jpg", "image/jpeg")
    };
    Some(Upload { file_name: name.into(), mime: mime.into(), bytes: encoded.into() })
}

impl Salve {
    fn make_copy(&mut self, _: &mut Window, cx: &mut Cx) {
        let Some(file) = self.attachment.as_ref() else { return };
        if !matches!(self.form.photo_copy, CopyState::Original | CopyState::Failed) {
            return;
        }
        let job = Rc::new(());
        self.form.photo_copy = CopyState::Preparing(Rc::clone(&job));
        let source = Arc::clone(&file.bytes);
        let bytes = Arc::clone(&source);
        let result = cx.background_executor().spawn(async move { still(&bytes) });
        cx.spawn(async move |this, cx| {
            let copy = result.await;
            let _ = this.update(cx, |s, cx| {
                if !matches!(&s.form.photo_copy, CopyState::Preparing(current) if Rc::ptr_eq(current, &job))
                    || !s.attachment.as_ref().is_some_and(|f| Arc::ptr_eq(&source, &f.bytes))
                {
                    return;
                }
                s.form.photo_copy = CopyState::Failed;
                let mut budget = AttachmentBudget::new(s.platform.kind());
                if let Some(copy) = copy
                    && std::iter::once(&copy)
                        .chain(&s.desk.extra)
                        .all(|file| budget.include(file.bytes.len() as u64).is_ok())
                    && let Some(original) = s.attachment.take()
                {
                    s.set_attachment(Some(copy), cx);
                    s.form.photo_copy = CopyState::Selected(original);
                    s.desk.zoom = 1.;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn photo_controls(&self) -> Div {
        let t = self.t;
        let base = col().w_full().items_center().flex_none().px_3().gap_2();
        let detail = |text| label(text, 13., 0xd4d5e0).text_center();
        match &self.form.photo_copy {
            CopyState::Original | CopyState::Failed => {
                let text = if matches!(self.form.photo_copy, CopyState::Failed) {
                    t.photo_copy_failed
                } else {
                    t.photo_copy_hint
                };
                base.child(detail(text)).child(self.primary("shield-check", t.photo_copy, Self::make_copy))
            }
            CopyState::Preparing(_) => base.child(detail(t.photo_copy_busy)),
            CopyState::Selected(original) => {
                let size = |v: &Upload| chat::file_size(v.bytes.len() as u64);
                let sizes =
                    self.attachment.as_ref().map(|file| format!("{} → {}", size(original), size(file)));
                base.child(detail(t.photo_copy_ready))
                    .when_some(sizes, |d, sizes| d.child(bold(sizes, 13., WHITE)))
                    .child(
                        row()
                            .gap_2()
                            .child(self.btn("refresh-cw", t.revert, |s, _, cx| {
                                if let CopyState::Selected(original) = std::mem::take(&mut s.form.photo_copy)
                                {
                                    s.set_attachment(Some(original), cx);
                                    s.desk.zoom = 1.;
                                }
                            }))
                            .child(self.primary("check", t.close, Self::close)),
                    )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageEncoder as _, ImageFormat};

    #[test]
    fn camera_copy_applies_orientation_and_drops_metadata() {
        let mut bytes = vec![];
        let mut encoder = JpegEncoder::new(&mut bytes);
        // A little-endian TIFF orientation tag, value 6 (90 degrees clockwise).
        let exif = b"II\x2a\x00\x08\x00\x00\x00\x01\x00\x12\x01\x03\x00\x01\x00\x00\x00\x06\x00\x00\x00\x00\x00\x00\x00".to_vec();
        encoder.set_exif_metadata(exif).unwrap();
        encoder.encode(&[125; 3 * 6 * 4], 6, 4, image::ExtendedColorType::Rgb8).unwrap();
        assert!(bytes.windows(4).any(|v| v == b"Exif"));
        let file = still(&bytes).unwrap();
        assert_eq!(file.file_name.as_ref(), "salve.jpg");
        let image = image::load_from_memory(&file.bytes).unwrap();
        assert_eq!((image.width(), image.height()), (4, 6));
        assert!(!file.bytes.windows(4).any(|v| v == b"Exif"));
    }

    #[test]
    fn transparent_copy_is_bounded_and_invalid_files_never_fall_back_to_the_original() {
        let image = DynamicImage::new_rgba8(3200, 100);
        let mut data = Cursor::new(Vec::new());
        image.write_to(&mut data, ImageFormat::Png).unwrap();
        let file = still(data.get_ref()).unwrap();
        let copy = image::load_from_memory(&file.bytes).unwrap();
        assert!(copy.color().has_alpha());
        assert_eq!((copy.width(), copy.height()), (MAX_SIDE, 80));
        assert_eq!(file.mime.as_ref(), "image/png");
        assert!(still(b"not a picture").is_none());
    }
}
