/// Device storage for the Matrix session and local database passphrase.
pub trait SecretStore: Send + Sync {
    /// Return `Ok(None)` when no value exists.
    ///
    /// # Errors
    /// An existing value could not be read. Never treat this as absence.
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    /// Preserve an unreadable value before overwriting it.
    fn preserve(&self, _key: &str) {}
    /// # Errors
    /// Return diagnostic details if the system rejects the write.
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn remove(&self, key: &str);
}

/// Files protected by DPAPI under the current Windows user account.
#[cfg(windows)]
pub struct DpapiSecrets {
    dir: std::path::PathBuf,
}

#[cfg(windows)]
impl DpapiSecrets {
    pub fn new(dir: impl Into<std::path::PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub(crate) fn protect(bytes: &[u8]) -> Result<Vec<u8>, String> {
        dpapi::transform(bytes, true).ok_or_else(|| "DPAPI encryption failed".to_owned())
    }

    pub(crate) fn unprotect(bytes: &[u8]) -> Result<Vec<u8>, String> {
        dpapi::transform(bytes, false).ok_or_else(|| "DPAPI decryption failed".to_owned())
    }

    fn path(&self, key: &str) -> std::path::PathBuf {
        self.dir.join(format!("{key}.dpapi"))
    }
}

#[cfg(windows)]
impl SecretStore for DpapiSecrets {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        let sealed = match std::fs::read(self.path(key)) {
            Ok(sealed) => sealed,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.to_string()),
        };
        let plain = Self::unprotect(&sealed)?;
        String::from_utf8(plain).map(Some).map_err(|error| error.to_string())
    }

    fn preserve(&self, key: &str) {
        let path = self.path(key);
        if let Err(error) = std::fs::copy(&path, path.with_extension("unreadable")) {
            log::warn!(error:? = error; "Could not back up stored credential");
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let sealed = Self::protect(value.as_bytes())?;
        std::fs::create_dir_all(&self.dir).map_err(|error| error.to_string())?;
        let path = self.path(key);
        let partial = path.with_extension("tmp");
        std::fs::write(&partial, sealed).map_err(|error| error.to_string())?;
        std::fs::rename(&partial, path).map_err(|error| error.to_string())
    }

    fn remove(&self, key: &str) {
        if let Err(error) = std::fs::remove_file(self.path(key))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!(error:? = error; "Could not delete stored credential");
        }
    }
}

#[cfg(windows)]
mod dpapi {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };

    /// Encrypt (`protect`) or decrypt under the current user.
    pub(super) fn transform(input: &[u8], protect: bool) -> Option<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: u32::try_from(input.len()).ok()?,
            pbData: input.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        // SAFETY: `input` points to `cbData` valid bytes that DPAPI only reads. Optional pointer parameters
        // are null and the call initializes `output`.
        let ok = unsafe {
            if protect {
                CryptProtectData(
                    &input,
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                    std::ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            }
        };
        if ok == 0 || output.pbData.is_null() {
            return None;
        }
        // SAFETY: On success DPAPI returns `cbData` bytes allocated with `LocalAlloc`. Copy them before
        // freeing the allocation exactly once.
        unsafe {
            let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(output.pbData.cast());
            Some(bytes)
        }
    }
}

/// Origin-scoped `localStorage`. Any script running on this origin can read its contents.
#[cfg(target_family = "wasm")]
#[derive(Default)]
pub struct BrowserSecrets;

#[cfg(target_family = "wasm")]
impl BrowserSecrets {
    fn storage() -> Option<web_sys::Storage> {
        web_sys::window()?.local_storage().ok()?
    }
}

/// Where [`BrowserSecrets`] keeps the copy made by [`SecretStore::preserve`].
#[cfg(target_family = "wasm")]
pub(crate) fn backup_key(key: &str) -> String {
    format!("{key}.unreadable")
}

#[cfg(target_family = "wasm")]
impl SecretStore for BrowserSecrets {
    fn get(&self, key: &str) -> Result<Option<String>, String> {
        let storage = Self::storage().ok_or_else(|| "localStorage unavailable".to_owned())?;
        storage
            .get_item(&format!("salve.{key}"))
            .map_err(|_| "The browser denied a localStorage read".to_owned())
    }

    fn preserve(&self, key: &str) {
        if let Ok(Some(value)) = self.get(key)
            && let Err(error) = self.set(&backup_key(key), &value)
        {
            log::warn!("Could not back up stored credential: {error}");
        }
    }

    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let storage = Self::storage().ok_or_else(|| "localStorage unavailable".to_owned())?;
        storage
            .set_item(&format!("salve.{key}"), value)
            .map_err(|_| "The browser denied a localStorage write".to_owned())
    }

    fn remove(&self, key: &str) {
        if let Some(storage) = Self::storage()
            && storage.remove_item(&format!("salve.{key}")).is_err()
        {
            log::warn!("Could not delete stored credential");
        }
    }
}
