//! A package attached to the installer executable.
//!
//! The data starts right after the last PE section. Code signing appends its certificate after it, so an
//! installer can be signed once complete and still find its package.

use crate::{PackageError, PackageInfo};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
};

const MAGIC: &[u8; 16] = b"SALVE-PACKAGE-01";
const MAX_INFO: u32 = 4096;

/// An open package positioned at its first byte.
pub struct Bundle {
    pub info: PackageInfo,
    pub size: u64,
    pub package: io::Take<File>,
}

/// Write an installer made of `setup` and a package.
///
/// # Errors
/// Fail if `setup` is not a plain executable or already carries data.
pub fn attach(
    setup: &[u8],
    info: &PackageInfo,
    package: &[u8],
    output: &mut impl Write,
) -> Result<(), PackageError> {
    info.validate()?;
    if image_end(&mut io::Cursor::new(setup))? != Some(setup.len() as u64) {
        return Err(PackageError::Invalid("the setup program is not a plain unsigned executable".into()));
    }
    let info = serde_json::to_vec(info)?;
    let length = u32::try_from(info.len()).ok().filter(|length| *length <= MAX_INFO);
    let length = length.ok_or_else(|| PackageError::Invalid("package information is too long".into()))?;
    output.write_all(setup)?;
    output.write_all(MAGIC)?;
    output.write_all(&length.to_le_bytes())?;
    output.write_all(&info)?;
    output.write_all(&(package.len() as u64).to_le_bytes())?;
    output.write_all(package)?;
    Ok(())
}

/// Open the package attached to an executable. `None` if it carries nothing.
///
/// # Errors
/// Fail on unreadable or truncated files.
pub fn open(mut file: File) -> Result<Option<Bundle>, PackageError> {
    let Some(start) = image_end(&mut file)? else { return Ok(None) };
    let end = file.seek(SeekFrom::End(0))?;
    if end <= start {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(start))?;
    let mut magic = [0; 16];
    match file.read_exact(&mut magic) {
        Ok(()) if magic == *MAGIC => {}
        Ok(()) => return Ok(None),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let length = u32::from_le_bytes(read_array(&mut file)?);
    if length > MAX_INFO {
        return Err(PackageError::Invalid("package information is too long".into()));
    }
    let mut info = vec![0; length as usize];
    file.read_exact(&mut info)?;
    let info = PackageInfo::parse(&info)?;
    let size = u64::from_le_bytes(read_array(&mut file)?);
    if end.saturating_sub(file.stream_position()?) < size {
        return Err(PackageError::Invalid("the download is incomplete".into()));
    }
    Ok(Some(Bundle { info, size, package: file.take(size) }))
}

fn read_array<const N: usize>(reader: &mut impl Read) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// End of the last section of a PE file. `None` for other files.
fn image_end(file: &mut (impl Read + Seek)) -> io::Result<Option<u64>> {
    let mut read = || -> io::Result<Option<u64>> {
        file.seek(SeekFrom::Start(0))?;
        if &read_array(file)? != b"MZ" {
            return Ok(None);
        }
        file.seek(SeekFrom::Start(0x3c))?;
        let header = u64::from(u32::from_le_bytes(read_array(file)?));
        file.seek(SeekFrom::Start(header))?;
        if &read_array(file)? != b"PE\0\0" {
            return Ok(None);
        }
        // COFF header: machine, section count, 12 bytes of tables, optional header size, characteristics.
        let coff: [u8; 20] = read_array(file)?;
        let sections = u16::from_le_bytes([coff[2], coff[3]]);
        let optional = u16::from_le_bytes([coff[16], coff[17]]);
        file.seek(SeekFrom::Current(i64::from(optional)))?;
        let mut end = 0;
        for _ in 0..sections {
            let section: [u8; 40] = read_array(file)?;
            let field = |at: usize| {
                u64::from(u32::from_le_bytes([
                    section[at],
                    section[at + 1],
                    section[at + 2],
                    section[at + 3],
                ]))
            };
            // Raw data size and file offset.
            end = end.max(field(16) + field(20));
        }
        Ok((end > 0).then_some(end))
    };
    match read() {
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(None),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use semver::Version;
    use std::fs;

    /// Minimal PE layout with one section. Only the fields used above are meaningful.
    fn executable() -> Vec<u8> {
        let mut bytes = vec![0; 0x200];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c] = 0x40;
        bytes[0x40..0x44].copy_from_slice(b"PE\0\0");
        bytes[0x46] = 1; // One section and no optional header.
        bytes[0x58 + 16..0x58 + 20].copy_from_slice(&0x100u32.to_le_bytes());
        bytes[0x58 + 20..0x58 + 24].copy_from_slice(&0x100u32.to_le_bytes());
        bytes
    }

    #[test]
    fn finds_the_package_even_after_signing() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("setup.exe");
        let info =
            PackageInfo { id: "Salve".into(), version: Version::new(1, 2, 3), exe: "salve.exe".into() };
        let read = || open(File::open(&path).unwrap());

        fs::write(&path, executable()).unwrap();
        assert!(read().unwrap().is_none());

        let mut bytes = Vec::new();
        attach(&executable(), &info, b"package bytes", &mut bytes).unwrap();
        assert!(attach(&bytes, &info, b"again", &mut Vec::new()).is_err());
        fs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
        assert!(read().is_err(), "truncated download");

        bytes.extend(b"certificate");
        fs::write(&path, bytes).unwrap();
        let mut bundle = read().unwrap().unwrap();
        assert_eq!(bundle.info, info);
        let mut package = Vec::new();
        bundle.package.read_to_end(&mut package).unwrap();
        assert_eq!(package, b"package bytes");
    }

    #[test]
    fn other_files_carry_nothing() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("file");
        for bytes in [&b""[..], b"MZ", b"text file"] {
            fs::write(&path, bytes).unwrap();
            assert!(open(File::open(&path).unwrap()).unwrap().is_none());
        }
    }
}
