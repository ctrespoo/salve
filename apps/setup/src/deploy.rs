//! Replace the application files as a unit. The previous version stays in place until the new one is ready.

use crate::run::report;
use anyhow::{Context as _, Result, ensure};
use salve_package::{CURRENT, HELPER, PACKAGES, PackageInfo, unpack};
use std::{
    fs,
    io::{self, Read},
    path::Path,
    thread::sleep,
    time::Duration,
};

const STAGING: &str = "staging";
const PREVIOUS: &str = "previous";
const OLD_HELPER: &str = "Update.old.exe";

/// Extract a package and switch to it. `before_switch` must close the running application.
///
/// On failure the previous version remains installed.
pub(crate) fn deploy(
    root: &Path,
    expected: &PackageInfo,
    package: impl Read,
    before_switch: impl FnOnce() -> Result<()>,
) -> Result<()> {
    fs::create_dir_all(root).with_context(|| format!("create {}", root.display()))?;
    let [current, staging, previous] = [CURRENT, STAGING, PREVIOUS].map(|name| root.join(name));
    recover(root)?;
    remove(&staging)?;
    let result = (|| {
        let info = unpack(package, &staging).context("extract the package")?;
        ensure!(info == *expected, "the package contains {} {}", info.id, info.version);
        ensure!(staging.join(HELPER).is_file(), "the package has no {HELPER}");
        before_switch()?;
        remove(&previous)?;
        switch(&current, &staging, &previous)
    })();
    if result.is_err() {
        // The original error matters more. The next run tries again.
        let _ = remove(&staging);
        return result;
    }
    if let Err(error) = adopt_helper(root) {
        // The new version is already active. With a helper still in place, it must be registered.
        if !root.join(HELPER).is_file() {
            return Err(error);
        }
        report(&error.context("keep the previous helper"));
    }
    // Leftovers waste space but do not affect the new version.
    let _ = remove(&previous);
    let _ = remove(&root.join(PACKAGES));
    Ok(())
}

/// A power loss may have interrupted a switch between its two renames. Put the previous version back.
pub(crate) fn recover(root: &Path) -> Result<()> {
    let [current, previous] = [CURRENT, PREVIOUS].map(|name| root.join(name));
    if !current.exists() && previous.exists() {
        rename(&previous, &current)?;
    }
    Ok(())
}

fn switch(current: &Path, staging: &Path, previous: &Path) -> Result<()> {
    let replacing = current.exists();
    if replacing {
        rename(current, previous).context("set the previous version aside")?;
    }
    let result = rename(staging, current).context("activate the new version");
    if result.is_err() && replacing {
        rename(previous, current).context("restore the previous version")?;
    }
    result
}

/// Move the helper out of the package. A running executable can be renamed but not overwritten.
fn adopt_helper(root: &Path) -> Result<()> {
    let [helper, old] = [HELPER, OLD_HELPER].map(|name| root.join(name));
    // The previous helper keeps working and the next update tries again, so do not wait long.
    remove_within(BRIEF, &old).context("remove the old helper")?;
    switch(&helper, &root.join(CURRENT).join(HELPER), &old).context("install the helper")?;
    // This fails while the old helper is the running program. The next update removes it.
    let _ = fs::remove_file(&old);
    Ok(())
}

pub(crate) fn remove(path: &Path) -> io::Result<()> {
    remove_within(PATIENT, path)
}

fn remove_within(attempts: u32, path: &Path) -> io::Result<()> {
    retry(attempts, || match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    })
}

fn rename(from: &Path, to: &Path) -> Result<()> {
    retry(PATIENT, || fs::rename(from, to))
        .with_context(|| format!("move {} to {}", from.display(), to.display()))
}

/// Attempts spread over five seconds and one second.
const PATIENT: u32 = 50;
const BRIEF: u32 = 10;

/// Antivirus scanners and closing processes hold new or recently used files for a moment.
fn retry(attempts: u32, mut action: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    const SHARING_VIOLATION: i32 = 32;
    for _ in 0..attempts {
        match action() {
            Err(error)
                if error.kind() == io::ErrorKind::PermissionDenied
                    || error.kind() == io::ErrorKind::DirectoryNotEmpty
                    || error.raw_os_error() == Some(SHARING_VIOLATION) =>
            {
                sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
    action()
}

/// Total size of the installed files, for Windows Settings.
pub(crate) fn size(directory: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(directory) else { return 0 };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(metadata) if metadata.is_dir() => size(&entry.path()),
            Ok(metadata) => metadata.len(),
            Err(_) => 0,
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::bail;
    use salve_package::pack;
    use std::path::PathBuf;

    fn package(root: &Path, version: &str) -> (PackageInfo, Vec<u8>) {
        let app = root.join(format!("app-{version}"));
        fs::create_dir_all(&app).unwrap();
        fs::write(app.join("probe.exe"), version).unwrap();
        fs::write(app.join(HELPER), format!("helper {version}")).unwrap();
        fs::write(app.join(format!("only-{version}.txt")), "").unwrap();
        let json = format!(r#"{{"id":"Probe","version":"{version}","exe":"probe.exe"}}"#);
        let info = PackageInfo::parse(json.as_bytes()).unwrap();
        let mut bytes = Vec::new();
        pack(&app, &info, &mut bytes).unwrap();
        (info, bytes)
    }

    struct Fixture {
        _directory: tempfile::TempDir,
        root: PathBuf,
        first: (PackageInfo, Vec<u8>),
        second: (PackageInfo, Vec<u8>),
    }

    impl Fixture {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let [first, second] = ["1.0.0", "2.0.0"].map(|version| package(directory.path(), version));
            Self { root: directory.path().join("root"), _directory: directory, first, second }
        }

        fn deploy(&self, (info, bytes): &(PackageInfo, Vec<u8>)) -> Result<()> {
            deploy(&self.root, info, bytes.as_slice(), || Ok(()))
        }

        fn assert_version(&self, version: &str) {
            assert_eq!(fs::read_to_string(self.root.join("current/probe.exe")).unwrap(), version);
            assert_eq!(fs::read_to_string(self.root.join(HELPER)).unwrap(), format!("helper {version}"));
            let mut names: Vec<_> =
                fs::read_dir(&self.root).unwrap().map(|entry| entry.unwrap().file_name()).collect();
            names.sort();
            assert_eq!(names, [HELPER, CURRENT], "leftovers");
        }
    }

    #[test]
    fn installs_and_replaces_the_whole_directory() {
        let fixture = Fixture::new();
        fixture.deploy(&fixture.first).unwrap();
        fixture.assert_version("1.0.0");
        fs::create_dir(fixture.root.join(PACKAGES)).unwrap();
        fixture.deploy(&fixture.second).unwrap();
        fixture.assert_version("2.0.0");
        assert!(!fixture.root.join("current/only-1.0.0.txt").exists());
    }

    #[test]
    fn keeps_the_previous_version_when_anything_fails() {
        let fixture = Fixture::new();
        fixture.deploy(&fixture.first).unwrap();
        let (info, bytes) = &fixture.second;
        assert!(deploy(&fixture.root, info, &bytes[..bytes.len() / 2], || Ok(())).is_err());
        fixture.assert_version("1.0.0");
        assert!(deploy(&fixture.root, &fixture.first.0, bytes.as_slice(), || Ok(())).is_err());
        fixture.assert_version("1.0.0");
        assert!(deploy(&fixture.root, info, bytes.as_slice(), || bail!("still running")).is_err());
        fixture.assert_version("1.0.0");
    }

    #[test]
    fn restores_the_previous_version_if_the_new_one_cannot_be_activated() {
        let fixture = Fixture::new();
        fixture.deploy(&fixture.first).unwrap();
        let [current, missing, previous] = [CURRENT, "missing", PREVIOUS].map(|name| fixture.root.join(name));
        assert!(switch(&current, &missing, &previous).is_err());
        fixture.assert_version("1.0.0");
    }

    #[test]
    fn a_locked_old_helper_does_not_fail_an_activated_version() {
        use std::os::windows::fs::OpenOptionsExt as _;
        let fixture = Fixture::new();
        fixture.deploy(&fixture.first).unwrap();
        let old = fixture.root.join(OLD_HELPER);
        fs::write(&old, "").unwrap();
        // An antivirus scan holds the file without sharing it.
        let _lock = fs::File::options().read(true).share_mode(0).open(&old).unwrap();
        fixture.deploy(&fixture.second).unwrap();
        assert_eq!(fs::read_to_string(fixture.root.join("current/probe.exe")).unwrap(), "2.0.0");
        assert_eq!(fs::read_to_string(fixture.root.join(HELPER)).unwrap(), "helper 1.0.0");
    }

    #[test]
    fn recovers_from_an_interrupted_switch() {
        let fixture = Fixture::new();
        fixture.deploy(&fixture.first).unwrap();
        fs::rename(fixture.root.join(CURRENT), fixture.root.join(PREVIOUS)).unwrap();
        let (info, bytes) = &fixture.second;
        assert!(deploy(&fixture.root, info, &bytes[..9], || Ok(())).is_err());
        fixture.assert_version("1.0.0");
        // An interrupted extraction leaves its directory behind.
        fs::create_dir(fixture.root.join(STAGING)).unwrap();
        fixture.deploy(&fixture.second).unwrap();
        fixture.assert_version("2.0.0");
    }
}
