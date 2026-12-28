//! Downloaded packages. Check them against the signed feed before every use.

use crate::{
    feed::{MAX_PACKAGE_BYTES, Release, is_package_file_name},
    source::UpdateError,
};
use salve_package::{PACKAGES, sha256};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

pub(crate) fn path(root: &Path, release: &Release) -> Result<PathBuf, UpdateError> {
    if !is_package_file_name(&release.file) || !(1..=MAX_PACKAGE_BYTES).contains(&release.size) {
        return Err(UpdateError::Rejected(format!("rejected package: '{}'", release.file)));
    }
    Ok(root.join(PACKAGES).join(&release.file))
}

pub(crate) fn verify(file: &Path, release: &Release) -> Result<(), UpdateError> {
    let metadata = fs::symlink_metadata(file)?;
    let intact = metadata.is_file()
        && metadata.len() == release.size
        && sha256(File::open(file)?)?.eq_ignore_ascii_case(&release.sha256);
    if intact { Ok(()) } else { Err(UpdateError::Rejected(format!("damaged package: '{}'", release.file))) }
}

/// Reuse an intact download or replace it with `download`, which receives the path to write.
/// Older packages are removed.
pub(crate) fn obtain(
    root: &Path,
    release: &Release,
    download: impl FnOnce(&Path) -> Result<(), UpdateError>,
) -> Result<(), UpdateError> {
    let file = path(root, release)?;
    match verify(&file, release) {
        Ok(()) => return Ok(()),
        Err(UpdateError::Storage(error)) if error.kind() == io::ErrorKind::NotFound => {}
        Err(UpdateError::Rejected(_)) => log::warn!("Discarding damaged or incomplete updates"),
        Err(error) => return Err(error),
    }
    let directory = root.join(PACKAGES);
    match fs::remove_dir_all(&directory) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error.into()),
        _ => fs::create_dir_all(&directory)?,
    }
    // An interrupted download never has the final name.
    let partial = file.with_extension("part");
    let result = download(&partial).and_then(|()| verify(&partial, release));
    if let Err(error) = result {
        // Report the original failure. The next attempt clears the directory.
        let _ = fs::remove_file(&partial);
        return Err(error);
    }
    Ok(fs::rename(partial, file)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use semver::Version;

    #[test]
    fn reuses_only_intact_downloads() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let mut release = Release {
            version: Version::new(1, 1, 0),
            file: "Salve-1.1.0-win-x64.tar.zst".into(),
            size: 5,
            sha256: sha256(&b"hello"[..]).unwrap(),
            notes: String::new(),
        };
        let file = path(root, &release).unwrap();
        let write = |bytes: &'static [u8]| move |path: &Path| Ok(fs::write(path, bytes)?);
        let unused = |_: &Path| -> Result<(), UpdateError> { panic!("downloaded again") };

        obtain(root, &release, write(b"hello")).unwrap();
        obtain(root, &release, unused).unwrap();
        for bytes in [b"other".as_slice(), b"truncated"] {
            fs::write(&file, bytes).unwrap();
            assert!(verify(&file, &release).is_err());
            assert!(obtain(root, &release, write(b"wrong")).is_err());
            assert_eq!(fs::read_dir(root.join(PACKAGES)).unwrap().count(), 0);
            obtain(root, &release, write(b"hello")).unwrap();
            verify(&file, &release).unwrap();
        }
        fs::write(root.join(PACKAGES).join("Salve-1.0.0-win-x64.tar.zst"), "old").unwrap();
        fs::remove_file(&file).unwrap();
        obtain(root, &release, write(b"hello")).unwrap();
        assert_eq!(fs::read_dir(root.join(PACKAGES)).unwrap().count(), 1);
        release.file = "../old.tar.zst".into();
        assert!(obtain(root, &release, unused).is_err());
    }
}
