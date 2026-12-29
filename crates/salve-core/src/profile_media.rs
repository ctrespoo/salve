//! Compact Matrix profile art. Never pass an untrusted animation to GPUI.
use crate::{
    error::{self, Result},
    session::Session,
};
use image::{AnimationDecoder, ImageDecoder, ImageFormat, ImageReader, codecs::gif::GifDecoder};
use matrix_sdk::ruma::MxcUri;
use salve_api::{Failure, FailureKind, Outcome, ProfileFrame, ProfileMediaId, ProfileSlot, Upload};
use std::{io::Cursor, sync::Arc, time::Duration};

const MAX_BYTES: usize = ProfileSlot::MAX_BYTES;
const MAX_SIDE: u32 = 768;
const MAX_FRAMES: usize = 36;
const MAX_DECODED: usize = 8 * 1024 * 1024;

fn invalid() -> Failure {
    Failure::new(FailureKind::InvalidProfileImage, "Unsupported or oversized profile image")
}

pub(crate) fn valid_mxc(value: &str) -> Option<&MxcUri> {
    if value.len() > 512 {
        return None;
    }
    let uri = <&MxcUri>::from(value);
    let (_, id) = uri.parts().ok()?;
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) {
        return None;
    }
    Some(uri)
}

pub(crate) fn reference(value: &str) -> Option<ProfileMediaId> {
    valid_mxc(value).map(|uri| ProfileMediaId::new(uri.as_str()))
}

pub(crate) fn validate(id: &ProfileMediaId) -> Result<()> {
    valid_mxc(id.as_str()).map(|_| ()).ok_or_else(invalid)
}

fn limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODED as u64);
    limits
}

fn image_type(bytes: &[u8], slot: ProfileSlot) -> Result<ImageFormat> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err(invalid());
    }
    match image::guess_format(bytes).map_err(|_| invalid())? {
        ImageFormat::Gif if bytes.last() == Some(&0x3b) => Ok(ImageFormat::Gif),
        fmt @ (ImageFormat::Png | ImageFormat::Jpeg) if slot == ProfileSlot::Banner => Ok(fmt),
        _ => Err(invalid()),
    }
}

fn frame(mut pixels: image::RgbaImage, delay_ms: u32) -> ProfileFrame {
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
    }
    ProfileFrame {
        width: pixels.width(),
        height: pixels.height(),
        bgra: pixels.into_raw(),
        delay_ms: delay_ms.clamp(80, 5000),
    }
}

async fn decode_inner(bytes: &[u8], slot: ProfileSlot) -> Result<Vec<ProfileFrame>> {
    let fmt = image_type(bytes, slot)?;
    if fmt != ImageFormat::Gif {
        let mut reader = ImageReader::with_format(Cursor::new(bytes), fmt);
        reader.limits(limits());
        let pixels = reader.decode().map_err(|_| invalid())?.into_rgba8();
        return Ok(vec![frame(pixels, 0)]);
    }
    let mut decoder = GifDecoder::new(Cursor::new(bytes)).map_err(|_| invalid())?;
    decoder.set_limits(limits()).map_err(|_| invalid())?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(invalid());
    }
    let size = w as usize * h as usize * 4;
    let count = MAX_FRAMES.min(MAX_DECODED / size);
    let mut frames = Vec::new();
    for decoded in decoder.into_frames() {
        if frames.len() >= count {
            return Err(invalid());
        }
        let decoded = decoded.map_err(|_| invalid())?;
        if decoded.buffer().dimensions() != (w, h) {
            return Err(invalid());
        }
        let (num, den) = decoded.delay().numer_denom_ms();
        frames.push(frame(decoded.into_buffer(), num / den.max(1)));
        #[cfg(target_family = "wasm")]
        matrix_sdk::sleep::sleep(Duration::from_millis(1)).await;
    }
    if frames.is_empty() {
        return Err(invalid());
    }
    Ok(frames)
}

async fn decode(bytes: Arc<[u8]>, slot: ProfileSlot) -> Result<Vec<ProfileFrame>> {
    #[cfg(not(target_family = "wasm"))]
    {
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || runtime.block_on(decode_inner(&bytes, slot)))
            .await
            .map_err(error::unexpected)?
    }
    #[cfg(target_family = "wasm")]
    {
        matrix_sdk::sleep::sleep(Duration::from_millis(1)).await;
        decode_inner(&bytes, slot).await
    }
}

/// The conventional Matrix avatar always stays usable by clients without this extension.
pub(crate) async fn static_avatar(file: Upload) -> Result<Upload> {
    if image::guess_format(&file.bytes).ok() != Some(ImageFormat::Gif) {
        return Ok(file);
    }
    let first = decode(file.bytes, ProfileSlot::AvatarGif).await?.into_iter().next().ok_or_else(invalid)?;
    let mut pixels = image::RgbaImage::from_raw(first.width, first.height, first.bgra).ok_or_else(invalid)?;
    for p in pixels.pixels_mut() {
        p.0.swap(0, 2);
    }
    let mut output = Cursor::new(Vec::new());
    pixels.write_to(&mut output, ImageFormat::Png).map_err(error::unexpected)?;
    Ok(Upload { file_name: "avatar.png".into(), mime: "image/png".into(), bytes: output.into_inner().into() })
}

pub(crate) async fn upload(session: &Session, slot: ProfileSlot, mut file: Upload) -> Result<Outcome> {
    let _permit = session.profile_downloads.try_acquire().map_err(|_| invalid())?;
    let fmt = image_type(&file.bytes, slot)?;
    decode(Arc::clone(&file.bytes), slot).await?;
    file.mime = fmt.to_mime_type().into();
    let uri = crate::media::upload(&session.client, &file).await?;
    let id = reference(uri.as_str()).ok_or_else(invalid)?;
    Ok(Outcome::ProfileUpload { slot, id })
}

pub(crate) async fn load(session: &Session, slot: ProfileSlot, id: &ProfileMediaId) -> Result<Outcome> {
    let uri = valid_mxc(id.as_str()).ok_or_else(invalid)?;
    let _permit = session.profile_downloads.try_acquire().map_err(|_| invalid())?;
    let (origin, key) = uri.parts().map_err(|_| invalid())?;
    // Always contact the configured provider. The SDK's whole-file API can
    // allocate Content-Length before progress callbacks, so stream this route.
    let mut url = session.client.homeserver();
    url.path_segments_mut().map_err(|_| invalid())?.pop_if_empty().extend([
        "_matrix",
        "client",
        "v1",
        "media",
        "download",
        origin.as_str(),
        key,
    ]);
    let token = session.client.access_token().ok_or_else(invalid)?;
    let bytes = download(url, &token).await?;
    drop(token);
    let frames = decode(bytes.into(), slot).await?;
    Ok(Outcome::ProfileFrames(Arc::new(frames)))
}

#[cfg(not(target_family = "wasm"))]
async fn download(url: url::Url, token: &str) -> Result<Vec<u8>> {
    use futures_util::StreamExt;
    use matrix_sdk::reqwest;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| invalid())?;
    let response = client.get(url).bearer_auth(token).send().await.map_err(|_| invalid())?;
    if !response.status().is_success() || response.content_length().is_some_and(|n| n > MAX_BYTES as u64) {
        return Err(invalid());
    }
    let mut stream = response.bytes_stream();
    let mut data = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|_| invalid())?;
        if chunk.len() > MAX_BYTES - data.len() {
            return Err(invalid());
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

#[cfg(target_family = "wasm")]
async fn download(url: url::Url, token: &str) -> Result<Vec<u8>> {
    use wasm_bindgen::prelude::*;
    #[wasm_bindgen(inline_js = "
        export async function salveProfileBytes(url, token, limit) {
            const controller = new AbortController();
            const timeout = setTimeout(() => controller.abort(), 12000);
            try {
                const response = await fetch(url, {
                    signal: controller.signal, redirect: 'error', cache: 'no-store', credentials: 'omit',
                    headers: {Authorization: 'Bearer ' + token}
                });
                if (!response.ok || Number(response.headers.get('Content-Length')) > limit) throw Error();
                const reader = response.body.getReader();
                const buffer = new Uint8Array(limit);
                let used = 0;
                for (;;) {
                    const {done,value} = await reader.read();
                    if (done) return buffer.subarray(0,used);
                    if (used + value.length > limit) throw Error();
                    buffer.set(value,used);
                    used += value.length;
                }
            } finally {
                clearTimeout(timeout);
                controller.abort();
            }
        }
    ")]
    extern "C" {
        #[wasm_bindgen(catch,js_name=salveProfileBytes)]
        async fn fetch_bytes(url: &str, token: &str, limit: usize) -> std::result::Result<JsValue, JsValue>;
    }
    let bytes = fetch_bytes(url.as_str(), token, MAX_BYTES).await.map_err(|_| invalid())?;
    Ok(js_sys::Uint8Array::new(&bytes).to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::gif::GifEncoder;

    fn gif(size: u32, count: usize) -> Vec<u8> {
        let mut data = Vec::new();
        {
            let mut encoder = GifEncoder::new(&mut data);
            for _ in 0..count {
                let pixels = image::RgbaImage::from_pixel(size, size, image::Rgba([255, 20, 0, 255]));
                encoder.encode_frame(image::Frame::new(pixels)).unwrap();
            }
        }
        data
    }

    #[test]
    fn only_matrix_media_references_are_accepted() {
        for bad in [
            "https://example.org/x",
            "mxc://example.org/../x",
            "mxc://example.org/a?x",
            "mxc://example.org/",
            "mxc://example.org/a%2fb",
        ] {
            assert!(reference(bad).is_none());
        }
        assert!(reference("mxc://example.org:8448/abc_123-X").is_some());
    }

    #[cfg(windows)]
    #[test]
    fn gif_limits_and_conventional_avatar() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            for bytes in [b"GIF89a".to_vec(), vec![0; MAX_BYTES + 1], gif(769, 1), gif(2, 37), gif(512, 9)] {
                assert!(decode_inner(&bytes, ProfileSlot::AvatarGif).await.is_err());
            }
            let bytes = gif(24, 2);
            let frames = decode_inner(&bytes, ProfileSlot::Banner).await.unwrap();
            assert_eq!(frames.len(), 2);
            assert_eq!(frames[0].delay_ms, 80);
            assert_eq!(&frames[0].bgra[..4], &[0, 20, 255, 255]);
            let static_file = static_avatar(Upload {
                file_name: "x".into(),
                mime: "image/gif".into(),
                bytes: bytes.into(),
            })
            .await
            .unwrap();
            assert_eq!(image::guess_format(&static_file.bytes).unwrap(), ImageFormat::Png);
            assert!(decode_inner(&static_file.bytes, ProfileSlot::AvatarGif).await.is_err());
            assert_eq!(decode_inner(&static_file.bytes, ProfileSlot::Banner).await.unwrap().len(), 1);
        });
    }
}
