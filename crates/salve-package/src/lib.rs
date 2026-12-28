//! Windows package format and the layout of an installation.
//!
//! A package is a `.tar.zst` archive of the application directory. The installer executable is
//! [`salve-setup`](../../../apps/setup) with a package attached by [`bundle`]. An installation looks like
//! this, under `%LOCALAPPDATA%\<id>`:
//!
//! ```text
//! Update.exe    installs updates and uninstalls, same program as the installer
//! current\      application files, replaced as a whole
//! packages\     downloaded updates
//! ```

mod archive;
pub mod bundle;
mod update;

pub use archive::{pack, peek, unpack};
pub use update::UpdateRequest;

use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use std::{
    fmt::Write as _,
    fs, io,
    path::{Path, PathBuf},
};
use thiserror::Error;

/// Program that applies updates and uninstalls. Packages carry a copy in their root.
pub const HELPER: &str = "Update.exe";
/// Directory with the running application.
pub const CURRENT: &str = "current";
/// Directory with downloaded updates.
pub const PACKAGES: &str = "packages";
/// Package identity, stored with the application files so both are replaced together.
pub const INFO: &str = "package.json";

#[derive(Debug, Error)]
pub enum PackageError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("unreadable package information: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid package: {0}")]
    Invalid(String),
}

/// Identity of a packaged application.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct PackageInfo {
    /// Names the installation directory, shortcuts and registry entries.
    pub id: String,
    pub version: Version,
    /// Main executable in the package root.
    pub exe: String,
}

impl PackageInfo {
    /// # Errors
    /// Reject identities that are unsafe as file or registry names.
    pub fn parse(json: &[u8]) -> Result<Self, PackageError> {
        let info: Self = serde_json::from_slice(json)?;
        info.validate()?;
        Ok(info)
    }

    /// Read the identity stored in an application directory.
    ///
    /// # Errors
    /// Fail if the file is missing or invalid.
    pub fn read(directory: &Path) -> Result<Self, PackageError> {
        Self::parse(&fs::read(directory.join(INFO))?)
    }

    fn validate(&self) -> Result<(), PackageError> {
        let exe = self.exe.strip_suffix(".exe").unwrap_or_default();
        let plain =
            !exe.is_empty() && exe.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
        if !is_id(&self.id) || !plain || self.exe.eq_ignore_ascii_case(HELPER) || !is_stable(&self.version) {
            return Err(PackageError::Invalid(format!("identity {} {} {}", self.id, self.version, self.exe)));
        }
        Ok(())
    }
}

/// Accept only names that are safe as a directory and a registry key.
pub fn is_id(id: &str) -> bool {
    (1..=32).contains(&id.len()) && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// Releases use plain `major.minor.patch` versions.
pub fn is_stable(version: &Version) -> bool {
    version.pre.is_empty() && version.build.is_empty()
}

/// An installed application.
#[derive(Clone, Debug)]
pub struct Installation {
    pub root: PathBuf,
    pub info: PackageInfo,
}

impl Installation {
    /// Find the installation that contains an executable. `None` for development builds.
    pub fn containing(exe: &Path) -> Option<Self> {
        let directory = exe.parent().filter(|path| path.ends_with(CURRENT))?;
        let root = directory.parent()?.to_owned();
        let info = PackageInfo::read(directory).ok()?;
        root.join(HELPER).is_file().then_some(Self { root, info })
    }
}

/// Lowercase SHA-256 of everything left in the reader.
///
/// # Errors
/// Return the reader's error.
pub fn sha256(mut reader: impl io::Read) -> io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => hasher.update(&buffer[..read]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(hasher.finalize().iter().fold(String::with_capacity(64), |mut text, byte| {
        // Writing to a String cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identities_are_safe_names() {
        let parse = |id: &str, version: &str, exe: &str| {
            PackageInfo::parse(format!(r#"{{"id":"{id}","version":"{version}","exe":"{exe}"}}"#).as_bytes())
        };
        assert!(parse("Salve", "2026.1228.1", "salve.exe").is_ok());
        for (id, version, exe) in [
            ("", "1.0.0", "salve.exe"),
            ("..", "1.0.0", "salve.exe"),
            ("Sal/ve", "1.0.0", "salve.exe"),
            ("Salve", "1.0.0-beta", "salve.exe"),
            ("Salve", "1.0", "salve.exe"),
            ("Salve", "1.0.0", "../salve.exe"),
            ("Salve", "1.0.0", "salve"),
            ("Salve", "1.0.0", "update.exe"),
        ] {
            assert!(parse(id, version, exe).is_err(), "{id} {version} {exe}");
        }
    }

    #[test]
    fn finds_only_complete_installations() {
        let root = tempfile::tempdir().unwrap();
        let current = root.path().join(CURRENT);
        let exe = current.join("salve.exe");
        fs::create_dir(&current).unwrap();
        assert!(Installation::containing(&exe).is_none());
        fs::write(current.join(INFO), r#"{"id":"Salve","version":"1.2.3","exe":"salve.exe"}"#).unwrap();
        assert!(Installation::containing(&exe).is_none());
        fs::write(root.path().join(HELPER), "").unwrap();
        let found = Installation::containing(&exe).unwrap();
        assert_eq!(found.root, root.path());
        assert_eq!(found.info.version, Version::new(1, 2, 3));
        assert!(Installation::containing(&root.path().join("salve.exe")).is_none());
    }

    #[test]
    fn known_digest() {
        assert_eq!(
            sha256(&b"abc"[..]).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
