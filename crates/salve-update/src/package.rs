//! A cache hit in Velopack 1.2 skips the download and its checksum check.
//! Verify cached files against an asset obtained from the signed feed.

use crate::feed::{MAX_PACKAGE_BYTES, is_package_file_name};
use std::{
    fs, io,
    path::{Path, PathBuf},
};
use velopack::{Error, VelopackAsset, locator::create_config_from_root_dir, misc::calculate_sha1_sha256};

fn path(root: &Path, asset: &VelopackAsset) -> Result<PathBuf, Error> {
    if !is_package_file_name(&asset.FileName) || !(1..=MAX_PACKAGE_BYTES).contains(&asset.Size) {
        return Err(Error::InvalidPackage(asset.FileName.clone()));
    }
    Ok(create_config_from_root_dir(root).PackagesDir.join(&asset.FileName))
}

pub(super) fn verify(root: &Path, asset: &VelopackAsset) -> Result<(), Error> {
    let file = path(root, asset)?;
    let metadata = fs::symlink_metadata(&file)?;
    if !metadata.is_file() {
        return Err(Error::InvalidPackage(asset.FileName.clone()));
    }
    if metadata.len() != asset.Size {
        return Err(Error::SizeInvalid(file, asset.Size, metadata.len()));
    }
    let (_, digest) = calculate_sha1_sha256(&file)?;
    if !digest.eq_ignore_ascii_case(&asset.SHA256) {
        return Err(Error::ChecksumInvalid(file, asset.SHA256.clone(), digest));
    }
    Ok(())
}

/// Only discard a damaged regular file named by a signed release. Velopack
/// will download and verify a fresh copy when the file is absent.
pub(super) fn prepare(root: &Path, asset: &VelopackAsset) -> Result<(), Error> {
    match verify(root, asset) {
        Err(Error::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(Error::SizeInvalid(file, ..) | Error::ChecksumInvalid(file, ..)) => {
            log::warn!("Discarding corrupt cached update");
            Ok(fs::remove_file(file)?)
        }
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_before_reuse_and_again_before_restart() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let mut asset =
            VelopackAsset { FileName: "Salve-1.1.0-full.nupkg".into(), Size: 5, ..Default::default() };
        let file = path(root, &asset).unwrap();
        prepare(root, &asset).unwrap();
        assert!(verify(root, &asset).is_err());
        fs::create_dir(root.join("packages")).unwrap();
        fs::write(&file, b"hello").unwrap();
        asset.SHA256 = calculate_sha1_sha256(&file).unwrap().1.to_ascii_lowercase();
        prepare(root, &asset).unwrap();
        verify(root, &asset).unwrap();
        for bytes in [b"other".as_slice(), b"truncated"] {
            fs::write(&file, bytes).unwrap();
            assert!(verify(root, &asset).is_err());
            prepare(root, &asset).unwrap();
            assert!(!file.exists());
        }
        fs::create_dir(&file).unwrap();
        assert!(prepare(root, &asset).is_err());
        assert!(file.is_dir());
        asset.FileName = "../old.nupkg".into();
        assert!(prepare(root, &asset).is_err());
    }
}
