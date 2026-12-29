//! Windows file pickers.

use crate::{media, mime, window::Window};
use futures_channel::oneshot;
use salve_api::{AttachmentBudget, Failure, FailureKind, FileFilter, LocalFuture, PlatformKind, Upload};
use std::{
    fs,
    io::Read as _,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

/// Run disk I/O off the UI thread.
fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Failure> + Send + 'static,
) -> LocalFuture<Result<T, Failure>> {
    let (done, result) = oneshot::channel();
    let spawned = thread::Builder::new().name("salve-file".into()).spawn(move || {
        // The calling view may already have closed.
        let _ = done.send(work());
    });
    Box::pin(async move {
        spawned.map_err(|error| Failure::new(FailureKind::Unexpected, error.to_string()))?;
        result.await.map_err(|_| Failure::new(FailureKind::Unexpected, "File reader stopped"))?
    })
}

fn read<'a>(
    paths: impl ExactSizeIterator<Item = &'a Path>,
    filter: FileFilter,
) -> Result<Vec<Upload>, Failure> {
    let storage = |error: std::io::Error| Failure::new(FailureKind::Storage, error.to_string());
    let over_limit = |kind| Failure::new(kind, "Files exceed the draft limit");
    let mut budget = AttachmentBudget::new(PlatformKind::Windows);
    if paths.len() > AttachmentBudget::MAX_FILES {
        return Err(over_limit(budget.exceeded()));
    }
    let image_limit = filter.image_limit();
    let mut uploads = Vec::with_capacity(paths.len());
    for path in paths {
        let file = fs::File::open(path).map_err(storage)?;
        let metadata = file.metadata().map_err(storage)?;
        if !metadata.is_file() {
            return Err(Failure::new(FailureKind::Storage, "Select a regular file"));
        }
        let limit = image_limit.map_or(budget.remaining(), |bytes| bytes as u64);
        if image_limit.is_some() && metadata.len() > limit {
            return Err(over_limit(FailureKind::InvalidProfileImage));
        }
        if metadata.len() > budget.remaining() {
            return Err(over_limit(budget.exceeded()));
        }
        // The file can grow between the metadata query and the last read.
        let mut bytes = Vec::with_capacity(metadata.len() as usize);
        file.take(limit + 1).read_to_end(&mut bytes).map_err(storage)?;
        if image_limit.is_some() && bytes.len() as u64 > limit {
            return Err(over_limit(FailureKind::InvalidProfileImage));
        }
        budget.include(bytes.len() as u64).map_err(over_limit)?;
        uploads.push(Upload {
            file_name: path.file_name().map(|name| name.to_string_lossy()).unwrap_or_default().into(),
            mime: mime::from_path(path).into(),
            bytes: Arc::from(bytes),
        });
    }
    Ok(uploads)
}

/// Files with known paths, including files dropped on the window.
pub fn read_all(paths: Vec<PathBuf>) -> LocalFuture<Result<Vec<Upload>, Failure>> {
    blocking(move || read(paths.iter().map(PathBuf::as_path), FileFilter::Any))
}

pub fn pick(
    window: Option<Window>,
    filter: FileFilter,
    multiple: bool,
) -> LocalFuture<Result<Vec<Upload>, Failure>> {
    let mut dialog = rfd::AsyncFileDialog::new();
    if let Some(window) = &window {
        dialog = dialog.set_parent(window);
    }
    // The system shows this label in the filter list. Extensions already describe the format.
    dialog = match filter {
        FileFilter::Any => dialog,
        FileFilter::Images | FileFilter::Camera => dialog.add_filter("PNG, JPG, GIF, WebP", mime::IMAGES),
        FileFilter::Badge => dialog.add_filter("PNG, JPG", &["png", "jpg", "jpeg"]),
        FileFilter::Profile(salve_api::ProfileSlot::AvatarGif) => dialog.add_filter("GIF", &["gif"]),
        FileFilter::Profile(salve_api::ProfileSlot::Banner) => {
            dialog.add_filter("PNG, JPG, GIF", &["png", "jpg", "jpeg", "gif"])
        }
        FileFilter::ImagesAndVideos => {
            let extensions: Vec<&str> = mime::IMAGES.iter().chain(mime::VIDEOS).copied().collect();
            dialog.add_filter("PNG, JPG, MP4, WebM", &extensions)
        }
    };
    // Open the dialog synchronously while the user gesture is still active.
    let chosen: LocalFuture<Vec<rfd::FileHandle>> = if multiple {
        let picking = dialog.pick_files();
        Box::pin(async move { picking.await.unwrap_or_default() })
    } else {
        let picking = dialog.pick_file();
        Box::pin(async move { picking.await.into_iter().collect() })
    };
    Box::pin(async move {
        let chosen = chosen.await;
        blocking(move || read(chosen.iter().map(|file| file.path()), filter)).await
    })
}

pub fn save(window: Option<Window>, file: Upload) -> LocalFuture<Result<(), Failure>> {
    let mut dialog = rfd::AsyncFileDialog::new().set_file_name(mime::safe_file_name(&file.file_name));
    if let Some(window) = &window {
        dialog = dialog.set_parent(window);
    }
    let picking = dialog.save_file();
    Box::pin(async move {
        // Cancellation is a normal outcome.
        let Some(target) = picking.await else { return Ok(()) };
        blocking(move || {
            fs::write(target.path(), &file.bytes)
                .map_err(|error| Failure::new(FailureKind::Storage, error.to_string()))?;
            media::mark_downloaded(target.path());
            Ok(())
        })
        .await
    })
}
