//! Package archives. Only plain files inside the package directory are accepted.

use crate::{INFO, PackageError, PackageInfo, bundle::MAX_INFO};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
};

/// High ratio with an 8 MiB window. Decompression speed does not depend on the level.
const LEVEL: i32 = 19;

/// Archive an application directory. Equal inputs produce equal bytes.
///
/// # Errors
/// Fail if the identity is invalid, the main executable is missing or a file cannot be read.
pub fn pack(directory: &Path, info: &PackageInfo, output: impl Write) -> Result<(), PackageError> {
    info.validate()?;
    let mut files = Vec::new();
    list(directory, directory, &mut files)?;
    files.sort();
    if !files.iter().any(|file| file.as_os_str() == info.exe.as_str()) {
        return Err(PackageError::Invalid(format!("missing {}", info.exe)));
    }
    if files.iter().any(|file| file.as_os_str() == INFO) {
        return Err(PackageError::Invalid(format!("{INFO} is reserved")));
    }

    let mut encoder = zstd::Encoder::new(output, LEVEL)?;
    encoder.include_checksum(true)?;
    let mut archive = tar::Builder::new(encoder);
    let json = serde_json::to_vec_pretty(info)?;
    archive.append_data(&mut header(json.len() as u64), INFO, json.as_slice())?;
    for file in files {
        let source = File::open(directory.join(&file))?;
        let size = source.metadata()?.len();
        archive.append_data(&mut header(size), &file, source.take(size))?;
    }
    archive.into_inner()?.finish()?;
    Ok(())
}

fn header(size: u64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_size(size);
    header.set_mode(0o644);
    header
}

fn list(root: &Path, directory: &Path, files: &mut Vec<PathBuf>) -> Result<(), PackageError> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let (path, kind) = (entry.path(), entry.file_type()?);
        if kind.is_dir() {
            list(root, &path, files)?;
        } else if kind.is_file()
            && let Ok(relative) = path.strip_prefix(root)
        {
            files.push(relative.to_owned());
        } else {
            return Err(PackageError::Invalid(format!("unsupported file: {}", path.display())));
        }
    }
    Ok(())
}

/// Read the identity at the start of a package without extracting it.
///
/// # Errors
/// Fail if the archive does not start with a valid identity.
pub fn peek(package: impl Read) -> Result<PackageInfo, PackageError> {
    let mut archive = tar::Archive::new(zstd::Decoder::new(package)?);
    let missing = || PackageError::Invalid(format!("missing {INFO}"));
    let entry = archive.entries()?.next().ok_or_else(missing)??;
    if entry.path()?.as_os_str() != INFO {
        return Err(missing());
    }
    let mut json = Vec::new();
    entry.take(u64::from(MAX_INFO)).read_to_end(&mut json)?;
    PackageInfo::parse(&json)
}

/// Extract a package into a new directory and check its contents.
///
/// # Errors
/// Reject damaged archives, links and names outside the directory. The caller removes partial output.
pub fn unpack(package: impl Read, directory: &Path) -> Result<PackageInfo, PackageError> {
    fs::create_dir(directory)?;
    let mut archive = tar::Archive::new(zstd::Decoder::new(package)?);
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.into_owned();
        if entry.header().entry_type() != tar::EntryType::Regular || !is_inside(&name) {
            return Err(PackageError::Invalid(format!("rejected entry: {}", name.display())));
        }
        let path = directory.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = File::create_new(path)?;
        io::copy(&mut entry, &mut file)?;
        // The directory replaces a working version. Its contents must reach the disk first.
        file.sync_all()?;
    }
    // The archive ends before the compressed stream does. Read on to verify its checksum.
    io::copy(&mut archive.into_inner(), &mut io::sink())?;
    let info = PackageInfo::read(directory)?;
    if !directory.join(&info.exe).is_file() {
        return Err(PackageError::Invalid(format!("missing {}", info.exe)));
    }
    Ok(info)
}

/// Windows treats `:` as a drive or alternate stream separator.
fn is_inside(name: &Path) -> bool {
    name.components().next().is_some()
        && name.components().all(|part| match part {
            Component::Normal(part) => part.to_str().is_some_and(|part| !part.contains([':', '\\'])),
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use semver::Version;

    fn info() -> PackageInfo {
        PackageInfo { id: "Probe".into(), version: Version::new(1, 0, 0), exe: "probe.exe".into() }
    }

    fn packed(root: &Path) -> Vec<u8> {
        let app = root.join("app");
        fs::create_dir_all(app.join("licenses")).unwrap();
        fs::write(app.join("probe.exe"), vec![7; 300_000]).unwrap();
        fs::write(app.join("licenses/notice.txt"), "notice").unwrap();
        let mut bytes = Vec::new();
        pack(&app, &info(), &mut bytes).unwrap();
        bytes
    }

    #[test]
    fn round_trip_is_complete_and_reproducible() {
        let root = tempfile::tempdir().unwrap();
        let bytes = packed(root.path());
        assert_eq!(bytes, packed(root.path()));
        let out = root.path().join("out");
        assert_eq!(peek(bytes.as_slice()).unwrap(), info());
        assert_eq!(unpack(bytes.as_slice(), &out).unwrap(), info());
        assert_eq!(fs::read(out.join("probe.exe")).unwrap(), vec![7; 300_000]);
        assert_eq!(fs::read_to_string(out.join("licenses/notice.txt")).unwrap(), "notice");
        assert!(unpack(bytes.as_slice(), &out).is_err(), "must not mix versions");
    }

    #[test]
    fn rejects_damaged_archives() {
        let root = tempfile::tempdir().unwrap();
        let bytes = packed(root.path());
        for cut in [0, 10, bytes.len() / 2, bytes.len() - 1] {
            assert!(unpack(&bytes[..cut], &root.path().join(format!("cut-{cut}"))).is_err(), "{cut}");
        }
        let mut changed = bytes;
        let last = changed.len() - 1;
        changed[last] ^= 1;
        assert!(unpack(changed.as_slice(), &root.path().join("changed")).is_err());
    }

    #[test]
    fn rejects_links_and_names_outside_the_directory() {
        for name in ["../a", "/a", "a/../../b", "C:/a", "a:stream", "dir/a:stream", "a\\b", ""] {
            assert!(!is_inside(Path::new(name)) || cfg!(windows) && name == "a\\b", "{name}");
        }
        assert!(is_inside(Path::new("licenses/Rust.txt")));

        let root = tempfile::tempdir().unwrap();
        let mut archive = tar::Builder::new(zstd::Encoder::new(Vec::new(), 1).unwrap());
        let mut link = header(0);
        link.set_entry_type(tar::EntryType::Symlink);
        archive.append_link(&mut link, "link", "target").unwrap();
        let bytes = archive.into_inner().unwrap().finish().unwrap();
        assert!(matches!(unpack(bytes.as_slice(), &root.path().join("out")), Err(PackageError::Invalid(_))));
    }

    #[test]
    fn requires_the_main_executable() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("other.exe"), "").unwrap();
        assert!(pack(root.path(), &info(), io::sink()).is_err());
    }
}
