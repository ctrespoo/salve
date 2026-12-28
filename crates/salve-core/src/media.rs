//! Opaque media IDs, downloads, decryption, uploads and thumbnails.

use crate::{
    error::{self, Result},
    session::Session,
};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use matrix_sdk::{
    Client,
    attachment::Thumbnail,
    media::{MediaFormat, MediaRequestParameters, MediaThumbnailSettings},
    ruma::{MxcUri, OwnedMxcUri, UInt, events::room::MediaSource, media::Method},
};
use salve_api::{Failure, FailureKind, MediaId, Outcome, Upload};
use std::{cell::RefCell, collections::HashMap, io::Cursor};

/// Maximum thumbnail dimension on upload.
const THUMBNAIL_SIDE: u32 = 800;
/// Skip decoding larger images to avoid exhausting memory.
const MAX_DECODED_PIXELS: u64 = 64_000_000;

/// Download instructions for each [`MediaId`] exposed to the UI.
#[derive(Default)]
pub(crate) struct MediaRegistry {
    entries: RefCell<HashMap<MediaId, (MediaSource, Option<u32>)>>,
}

impl MediaRegistry {
    fn insert(&self, prefix: char, source: &MediaSource, side: Option<u32>) -> MediaId {
        let url = match source {
            MediaSource::Plain(url) => url,
            MediaSource::Encrypted(file) => &file.url,
        };
        let id = MediaId::new(format!("{prefix}:{url}"));
        self.entries.borrow_mut().entry(id.clone()).or_insert_with(|| (source.clone(), side));
        id
    }

    /// Small server-generated avatar.
    pub(crate) fn avatar(&self, url: &OwnedMxcUri) -> MediaId {
        self.insert('a', &MediaSource::Plain(url.clone()), Some(128))
    }

    pub(crate) fn sticker(&self, url: &OwnedMxcUri) -> MediaId {
        self.insert('s', &MediaSource::Plain(url.clone()), Some(160))
    }

    /// Full file.
    pub(crate) fn file(&self, source: &MediaSource) -> MediaId {
        self.insert('f', source, None)
    }

    /// Server thumbnails are only available for unencrypted media.
    pub(crate) fn server_thumbnail(&self, url: &MxcUri) -> MediaId {
        self.insert('t', &MediaSource::Plain(url.to_owned()), Some(THUMBNAIL_SIDE))
    }
}

impl Session {
    pub(crate) async fn load_media(&self, id: &MediaId) -> Result<Outcome> {
        let entry = self.media.entries.borrow().get(id).cloned();
        let (source, side) = entry.ok_or_else(|| error::not_found(id))?;
        let format = side.map_or(MediaFormat::File, |side| {
            let side = UInt::from(side);
            let mut settings = MediaThumbnailSettings::new(side, side);
            // Crop avatars to a square.
            if id.as_str().starts_with('a') {
                settings.method = Method::Crop;
            }
            MediaFormat::Thumbnail(settings)
        });
        let request = MediaRequestParameters { source, format };
        let bytes = self.client.media().get_media_content(&request, true).await.map_err(error::sdk)?;
        Ok(Outcome::Media(bytes.into()))
    }
}

pub(crate) fn mime_of(upload: &Upload) -> mime::Mime {
    upload.mime.parse().unwrap_or(mime::APPLICATION_OCTET_STREAM)
}

/// Enforce the provider's size limit before uploading.
pub(crate) async fn check_size(client: &Client, size: usize) -> Result<()> {
    let limit = u64::from(client.load_or_fetch_max_upload_size().await.map_err(error::sdk)?);
    if size as u64 > limit {
        return Err(Failure::new(
            FailureKind::FileTooLarge { limit_bytes: Some(limit) },
            format!("{size} bytes"),
        ));
    }
    Ok(())
}

/// Upload publicly visible media such as avatars.
pub(crate) async fn upload(client: &Client, file: &Upload) -> Result<OwnedMxcUri> {
    check_size(client, file.bytes.len()).await?;
    let response =
        client.media().upload(&mime_of(file), file.bytes.to_vec(), None).await.map_err(error::sdk)?;
    Ok(response.content_uri)
}

pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) thumbnail: Option<Thumbnail>,
}

/// Read dimensions and generate a thumbnail for large images. Return `None` for unreadable input.
pub(crate) async fn picture(file: &Upload) -> Option<Picture> {
    let bytes = std::sync::Arc::clone(&file.bytes);
    #[cfg(not(target_family = "wasm"))]
    return tokio::task::spawn_blocking(move || measure(&bytes)).await.ok().flatten();
    #[cfg(target_family = "wasm")]
    return measure(&bytes);
}

pub(crate) fn decode(bytes: &[u8], limit: u64) -> Option<DynamicImage> {
    let reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    // Apply camera orientation before discarding image metadata.
    let orientation = decoder.orientation().ok()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > limit {
        return None;
    }
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(orientation);
    Some(picture)
}

fn measure(bytes: &[u8]) -> Option<Picture> {
    let picture = decode(bytes, MAX_DECODED_PIXELS)?;
    let (width, height) = (picture.width(), picture.height());
    let thumbnail = (width.max(height) > THUMBNAIL_SIDE).then(|| shrink(&picture)).flatten();
    Some(Picture { width, height, thumbnail })
}

fn shrink(picture: &DynamicImage) -> Option<Thumbnail> {
    let small = picture.thumbnail(THUMBNAIL_SIDE, THUMBNAIL_SIDE);
    let (width, height) = (small.width(), small.height());
    let (small, format, content_type) = if small.color().has_alpha() {
        (small, ImageFormat::Png, mime::IMAGE_PNG)
    } else {
        (DynamicImage::ImageRgb8(small.into_rgb8()), ImageFormat::Jpeg, mime::IMAGE_JPEG)
    };
    let mut data = Cursor::new(Vec::new());
    small.write_to(&mut data, format).ok()?;
    let data = data.into_inner();
    Some(Thumbnail {
        size: UInt::try_from(data.len() as u64).ok()?,
        data,
        content_type,
        width: UInt::from(width),
        height: UInt::from(height),
    })
}
