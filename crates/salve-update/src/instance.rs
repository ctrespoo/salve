use std::{fs::File, path::Path};

/// Whether this is the only running instance of the installation under `root`. Applying an update stops all
/// processes in that directory, including calls in other windows.
///
/// Each process holds a shared lock for its lifetime.
pub(crate) fn register(root: &Path) -> bool {
    let path = root.join("salve-running.lock");
    let file = match File::options().create(true).truncate(false).read(true).write(true).open(&path) {
        Ok(file) => file,
        Err(error) => {
            log::warn!(error:? = error; "Could not lock the installation");
            return false;
        }
    };
    let alone = file.try_lock().is_ok();
    if alone && let Err(error) = file.unlock() {
        log::warn!(error:? = error; "Could not release the exclusive lock");
    }
    // Wait for the lock. Another starting instance holds the exclusive lock only briefly. Without a shared
    // lock, subsequent instances would miss this window.
    if let Err(error) = file.lock_shared() {
        log::warn!(error:? = error; "Could not acquire a shared instance lock");
    }
    // The OS releases the lock when the process exits.
    std::mem::forget(file);
    alone
}
