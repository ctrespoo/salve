use crate::args::Args;
use anyhow::{Context, Result, bail, ensure};
use salve_package::{HELPER, PackageInfo, bundle, is_stable, sha256, unpack};
use salve_update::feed::{FEED_NAME, PACKAGE_EXTENSION, Release};
use semver::Version;
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

pub(crate) fn check_version(mut args: Args) -> Result<()> {
    let version = args.required("version")?;
    let published = args.optional("published");
    args.finish()?;
    check(&version, published.as_deref())?;
    println!("version {version} can be published");
    Ok(())
}

fn check(version: &str, published: Option<&str>) -> Result<Version> {
    let parsed = Version::parse(version).with_context(|| format!("invalid version: {version}"))?;
    if !is_stable(&parsed) {
        bail!("use only digits in {version} (x.y.z)");
    }
    if let Some(published) = published {
        let published = Version::parse(published.strip_prefix('v').unwrap_or(published))
            .with_context(|| format!("invalid published version: {published}"))?;
        ensure!(parsed > published, "version {version} must be newer than {published}");
    }
    Ok(parsed)
}

pub(crate) fn pack(mut args: Args) -> Result<()> {
    let directory = PathBuf::from(args.required("dir")?);
    let setup = PathBuf::from(args.required("setup")?);
    let out = PathBuf::from(args.required("out")?);
    let info = PackageInfo {
        id: args.required("app")?,
        version: check(&args.required("version")?, None)?,
        exe: args.required("exe")?,
    };
    let notes = args.optional("notes");
    args.finish()?;
    let notes = match notes {
        Some(path) => fs::read_to_string(&path).with_context(|| format!("read {path}"))?,
        None => String::new(),
    };
    // Windows editors may start a UTF-8 file with a byte order mark.
    create(&directory, &setup, &info, notes.trim_start_matches('\u{feff}'), &out)
}

fn create(directory: &Path, setup: &Path, info: &PackageInfo, notes: &str, out: &Path) -> Result<()> {
    fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let setup = fs::read(setup).with_context(|| format!("read {}", setup.display()))?;

    // The helper is the installer without a package. Add it to a copy of the application.
    let stage = tempfile::tempdir_in(out)?;
    let app = stage.path().join("app");
    copy(directory, &app)?;
    let helper = app.join(HELPER);
    ensure!(!helper.exists(), "{HELPER} is reserved");
    fs::write(&helper, &setup)?;

    let mut package = Vec::new();
    salve_package::pack(&app, info, &mut package)?;
    let file = format!("{}-{}-win-x64{PACKAGE_EXTENSION}", info.id, info.version);
    fs::write(out.join(&file), &package).with_context(|| format!("write {file}"))?;
    let release = Release {
        version: info.version.clone(),
        file,
        size: package.len() as u64,
        sha256: sha256(package.as_slice())?,
        notes: notes.to_owned(),
    };
    fs::write(out.join(FEED_NAME), serde_json::to_vec_pretty(&release)?)?;
    let installer = out.join(format!("{}-win-Setup.exe", info.id));
    bundle::attach(&setup, info, &package, &mut File::create(&installer)?)?;

    // Read the finished installer back. It must contain exactly the files that were packed.
    let bundle = bundle::open(File::open(&installer)?)?.context("the installer has no package")?;
    let extracted = stage.path().join("extracted");
    ensure!(unpack(bundle.package, &extracted)? == *info, "the installer has another identity");
    fs::remove_file(extracted.join(salve_package::INFO))?;
    ensure!(digests(&app)? == digests(&extracted)?, "the installer does not match the application");
    println!("packed: {} ({} bytes)", installer.display(), installer.metadata()?.len());
    println!("packed: {} ({} bytes)", release.file, release.size);
    Ok(())
}

fn files(root: &Path) -> Result<Vec<PathBuf>> {
    let (mut found, mut pending) = (Vec::new(), vec![root.to_owned()]);
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory).with_context(|| format!("list {}", directory.display()))? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                pending.push(entry.path());
            } else {
                found.push(entry.path().strip_prefix(root)?.to_owned());
            }
        }
    }
    found.sort();
    Ok(found)
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    for file in files(from)? {
        let target = to.join(&file);
        fs::create_dir_all(target.parent().context("file without a directory")?)?;
        fs::copy(from.join(&file), target).with_context(|| format!("copy {}", file.display()))?;
    }
    Ok(())
}

fn digests(root: &Path) -> Result<Vec<(PathBuf, String)>> {
    files(root)?.into_iter().map(|file| Ok((file.clone(), sha256(File::open(root.join(file))?)?))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_must_grow() {
        assert!(check("1.10.1", Some("v1.10.0")).is_ok());
        assert!(check("1.10.0", Some("1.10.0")).is_err());
        assert!(check("1.9.0", Some("v1.10.0")).is_err());
        assert!(check("0.1.0", None).is_ok());
        for invalid in ["1.0", "01.0.0", "1.0.0-beta", "1.0.0+a", "v1.0.0"] {
            assert!(check(invalid, None).is_err(), "{invalid}");
        }
    }
}
