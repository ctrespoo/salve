//! Device preferences stored in a JSON file.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

pub struct Settings {
    path: PathBuf,
    values: RefCell<BTreeMap<String, String>>,
    /// The file exists but could not be read, so saving would replace preferences nobody has seen.
    unread: Cell<bool>,
}

/// Keep a backup of unparsable settings as `.bak` and start with new preferences.
fn read(path: &Path) -> io::Result<BTreeMap<String, String>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error),
    };
    Ok(serde_json::from_slice(&bytes).unwrap_or_else(|error| {
        log::warn!(error:? = error; "Unreadable preferences, using defaults");
        if let Err(error) = fs::rename(path, path.with_extension("json.bak")) {
            log::warn!(error:? = error; "Could not back up old preferences");
        }
        BTreeMap::new()
    }))
}

impl Settings {
    pub fn load(path: PathBuf) -> Self {
        let (values, unread) = match read(&path) {
            Ok(values) => (values, false),
            Err(error) => {
                log::warn!(error:? = error; "Could not read preferences");
                (BTreeMap::new(), true)
            }
        };
        Self { path, values: RefCell::new(values), unread: Cell::new(unread) }
    }

    pub fn get(&self, key: &str) -> Option<String> {
        self.values.borrow().get(key).cloned()
    }

    /// Only update the on-disk snapshot in memory after a successful write.
    pub fn set(&self, key: &str, value: &str) -> bool {
        if self.unread.get() {
            match read(&self.path) {
                Ok(values) => *self.values.borrow_mut() = values,
                Err(error) => {
                    log::warn!(error:? = error; "Could not save preferences");
                    return false;
                }
            }
            self.unread.set(false);
        }
        let previous = {
            let mut values = self.values.borrow_mut();
            if values.get(key).is_some_and(|old| old == value) {
                return true;
            }
            values.insert(key.to_owned(), value.to_owned())
        };
        match self.save() {
            Ok(()) => true,
            Err(error) => {
                let mut values = self.values.borrow_mut();
                if let Some(old) = previous {
                    values.insert(key.to_owned(), old);
                } else {
                    values.remove(key);
                }
                log::warn!(error:? = error; "Could not save preferences");
                false
            }
        }
    }

    /// Write a sibling file and rename it to avoid leaving a partial file.
    fn save(&self) -> io::Result<()> {
        if let Some(directory) = self.path.parent() {
            fs::create_dir_all(directory)?;
        }
        let temporary = self.path.with_extension("json.tmp");
        fs::write(&temporary, serde_json::to_vec_pretty(&*self.values.borrow())?)?;
        fs::rename(temporary, &self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_write_is_retried_and_keeps_the_old_preference() {
        let root = std::env::temp_dir().join(format!("salve-write-test-{}", std::process::id()));
        let path = root.join("settings.json");
        let settings = Settings::load(path.clone());
        assert!(settings.set("public_read", "1"));
        let temp = path.with_extension("json.tmp");
        fs::create_dir(&temp).unwrap();
        assert!(!settings.set("public_read", "0"));
        assert!(!settings.set("notify_preview", "0"));
        assert_eq!(settings.get("public_read").as_deref(), Some("1"));
        assert!(settings.get("notify_preview").is_none());
        fs::remove_dir(temp).unwrap();
        assert!(settings.set("public_read", "0"));
        assert_eq!(Settings::load(path.clone()).get("public_read").as_deref(), Some("0"));
        fs::remove_file(path).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn a_file_that_could_not_be_read_is_not_overwritten() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let directory = std::env::temp_dir().join(format!("salve-locked-test-{}", std::process::id()));
        let path = directory.join("settings.json");
        fs::create_dir_all(&directory).unwrap();
        fs::write(&path, br#"{"theme":"light"}"#).unwrap();
        // Another process holds the file without sharing it.
        let lock = fs::File::options().read(true).share_mode(0).open(&path).unwrap();
        let settings = Settings::load(path.clone());
        assert!(!settings.set("tray", "0"));
        drop(lock);
        assert!(settings.set("tray", "0"));
        assert_eq!(settings.get("theme").as_deref(), Some("light"));
        assert_eq!(Settings::load(path).get("theme").as_deref(), Some("light"));
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn survives_a_restart_and_a_corrupted_file() {
        let directory = std::env::temp_dir().join(format!("salve-settings-test-{}", std::process::id()));
        let path = directory.join("settings.json");
        Settings::load(path.clone()).set("tema", "claro");
        assert_eq!(Settings::load(path.clone()).get("tema").as_deref(), Some("claro"));

        fs::write(&path, b"{quebrado").unwrap();
        let settings = Settings::load(path.clone());
        assert_eq!(settings.get("tema"), None);
        assert!(path.with_extension("json.bak").exists());
        settings.set("tema", "escuro");
        assert_eq!(Settings::load(path).get("tema").as_deref(), Some("escuro"));
        fs::remove_dir_all(directory).unwrap();
    }
}
