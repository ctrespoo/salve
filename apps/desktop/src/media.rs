//! Open received videos with the Windows default player.

use crate::{mime, system};
use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash as _, Hasher as _},
    io,
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

pub struct VideoCache {
    directory: PathBuf,
}

impl VideoCache {
    /// Clear previous playback files so decrypted copies do not accumulate across sessions.
    pub fn new(directory: PathBuf) -> Self {
        if let Err(error) = fs::remove_dir_all(&directory)
            && error.kind() != io::ErrorKind::NotFound
        {
            log::warn!(error:? = error; "Could not clear previous video files");
        }
        Self { directory }
    }

    /// `None` for non-video types. Derive the filename from the ID alone.
    pub fn path(&self, id: &str, mime_type: &str) -> Option<PathBuf> {
        let extension = mime::video_extension(mime_type)?;
        let mut hasher = DefaultHasher::new();
        id.hash(&mut hasher);
        Some(self.directory.join(format!("video-{:016x}.{extension}", hasher.finish())))
    }

    pub fn open(&self, id: &str, mime_type: &str, bytes: Arc<[u8]>) {
        let Some(path) = self.path(id, mime_type) else {
            return log::warn!("Rejected unsupported video format");
        };
        let spawned =
            thread::Builder::new().name("salve-video".into()).spawn(move || match store(&path, &bytes) {
                Ok(()) => system::open_file(&path),
                Err(error) => log::warn!(error:? = error; "Could not write video file"),
            });
        if let Err(error) = spawned {
            log::warn!(error:? = error; "Could not open video");
        }
    }
}

fn store(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Already written this session. Rewriting may fail while the player holds the file open.
    if fs::metadata(path).is_ok_and(|meta| meta.len() == bytes.len() as u64) {
        return Ok(());
    }
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    fs::write(path, bytes)?;
    mark_downloaded(path);
    Ok(())
}

/// Mark downloads as coming from the Internet so Windows can warn before running files received from
/// others.
pub fn mark_downloaded(path: &Path) {
    let mut zone = path.as_os_str().to_owned();
    zone.push(":Zone.Identifier");
    if let Err(error) = fs::write(zone, "[ZoneTransfer]\r\nZoneId=3\r\n") {
        log::warn!(error:? = error; "Volume cannot store download origin");
    }
}
