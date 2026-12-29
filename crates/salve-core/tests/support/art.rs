//! Profile media shared by the real Windows and browser tests.
use salve_api::{ProfileMediaId, Upload};

pub fn gif() -> Upload {
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        for c in [0, 128] {
            let pixels = image::RgbaImage::from_pixel(24, 24, image::Rgba([255, 0, c, 255]));
            encoder.encode_frame(image::Frame::new(pixels)).unwrap();
        }
    }
    Upload { file_name: "test.gif".into(), mime: "image/gif".into(), bytes: bytes.into() }
}

/// The local counter intercepts these synthetic IDs on the provider's media route.
pub fn rejected(reference: &ProfileMediaId) -> impl Iterator<Item = ProfileMediaId> + '_ {
    let origin = reference.as_str().rsplit_once('/').unwrap().0;
    ["absent", "salve-invalid", "salve-oversize", "salve-redirect", "salve-slow"]
        .into_iter()
        .map(move |id| ProfileMediaId::new(format!("{origin}/{id}")))
        .chain([ProfileMediaId::new("https://example.org/pixel")])
}
