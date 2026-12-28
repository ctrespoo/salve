//! Public Matrix links only. Identity verification is a separate flow.
use super::*;
use image::{ImageEncoder, codecs::png::PngEncoder};
use qrcodegen::{QrCode, QrCodeEcc};

/// The four-module white border is part of the QR code, including on dark themes.
/// Encode once per dialog. The modal releases this image when it closes.
fn encode(link: &str) -> Option<Vec<u8>> {
    const BORDER: i32 = 4;
    let qr = QrCode::encode_text(link, QrCodeEcc::Medium).ok()?;
    let units = qr.size() + 2 * BORDER;
    let scale = 2 * (224 / units).max(1);
    let size = (units * scale) as u32;
    let bitmap = image::GrayImage::from_fn(size, size, |x, y| {
        let dark = qr.get_module(x as i32 / scale - BORDER, y as i32 / scale - BORDER);
        image::Luma([if dark { 0 } else { 255 }])
    });
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(bitmap.as_raw(), size, size, image::ExtendedColorType::L8)
        .ok()?;
    Some(bytes)
}

pub(super) fn image(link: &str) -> Option<Arc<Image>> {
    encode(link).map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
}

pub(super) fn view(image: &Arc<Image>, size: f32) -> Div {
    div()
        .bg(rgb(0xffffff))
        .rounded(px(16.))
        .p_1()
        .self_center()
        .child(img(Arc::clone(image)).size(px(size)).object_fit(ObjectFit::Contain))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_codes_include_the_quiet_zone_and_large_inputs_can_use_a_link_instead() {
        let input = "https://matrix.to/#/@bia:example.org";
        let image = image::load_from_memory(&encode(input).unwrap()).unwrap().into_luma8();
        let modules = QrCode::encode_text(input, QrCodeEcc::Medium).unwrap().size() as u32;
        assert_eq!(image.width(), image.height());
        let border = 4 * (image.width() / (modules + 8));
        for (x, y, pixel) in image.enumerate_pixels() {
            if x < border || y < border || x >= image.width() - border || y >= image.height() - border {
                assert_eq!(pixel.0, [255]);
            }
        }
        assert_eq!(image.get_pixel(border, border).0, [0]);
        assert!(encode(&"a".repeat(5000)).is_none());
    }
}
