use crate::{
    command::Command,
    deploy::{self, deploy},
    registry,
    screen::{self, Progress},
    shortcut, system,
};
use anyhow::{Context as _, Result, bail, ensure};
use salve_package::{
    CURRENT, HELPER, PackageError, PackageInfo, UpdateRequest,
    bundle::{self, Bundle},
    is_id, sha256,
};
use std::{
    fs::File,
    io::Write as _,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};
use windows::Win32::UI::Shell::FOLDERID_LocalAppData;

pub(crate) fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            report(&error);
            ExitCode::FAILURE
        }
    }
}

/// The installation directory may not exist, so diagnostics go to the temporary directory.
pub(crate) fn report(error: &anyhow::Error) {
    let path = std::env::temp_dir().join("Salve-setup.log");
    if let Ok(mut file) = File::options().create(true).append(true).open(path) {
        // There is no other place to report a failure to write the log.
        let _ = writeln!(file, "{} {error:#}", env!("CARGO_PKG_VERSION"));
    }
}

fn run() -> Result<()> {
    system::restrict_library_search()?;
    let exe = std::env::current_exe().context("find this program")?;
    // The starting directory can be the one this program replaces or deletes.
    std::env::set_current_dir(std::env::temp_dir()).context("leave the starting directory")?;
    match Command::parse(std::env::args_os().skip(1))? {
        Command::Install { silent, desktop } => match bundle::open(File::open(&exe)?) {
            Ok(Some(bundle)) => screen::run(screen::Task::Install, silent, move |progress| {
                install(bundle, silent, desktop, progress)
            }),
            // Someone opened Update.exe directly.
            Ok(None) => open_installed(&exe),
            Err(error) => screen::run(screen::Task::Install, silent, move |_| Err(error.into())),
        },
        Command::Update(request) => update(&exe, request),
        Command::Uninstall { silent } => {
            screen::run(screen::Task::Uninstall, silent, move |_| uninstall(&exe))
        }
    }
}

fn root(id: &str) -> Result<PathBuf> {
    Ok(system::known_folder(&FOLDERID_LocalAppData)?.join(id))
}

fn open_installed(helper: &Path) -> Result<()> {
    let current = helper.parent().context("find the installation")?.join(CURRENT);
    let info = PackageInfo::read(&current).context("this file carries no package")?;
    system::launch(&current.join(info.exe), &[])?;
    Ok(())
}

fn install(bundle: Bundle, silent: bool, desktop: bool, progress: &Progress) -> Result<()> {
    let Bundle { info, size, package } = bundle;
    let root = root(&info.id)?;
    let current = root.join(CURRENT);
    let Some(_lock) = system::Exclusive::acquire(&info.id, Duration::from_secs(60))? else {
        bail!("another installation is still running");
    };
    let (installed, used) = existing(&root, &info.exe)?;
    // An old installer from the downloads folder must not downgrade the application and its data.
    let newer = installed.as_ref().is_some_and(|installed| {
        installed.id == info.id && installed.version > info.version && current.join(&installed.exe).is_file()
    });
    let info = match installed.as_ref().filter(|_| newer) {
        Some(installed) => installed.clone(),
        None => {
            deploy(&root, &info, progress.reader(package, size), || {
                progress.commit()?;
                system::stop_programs(&current)
            })?;
            info
        }
    };
    let _com = system::Com::new()?;
    registry::register(&root, &info)?;
    shortcut::create(&root, &info, desktop)?;
    // Keep the user's choice when repairing or migrating an installation.
    if !used {
        registry::enable_startup(&root, &info)?;
    }
    progress.finish();
    if !silent {
        let child = system::launch(&current.join(&info.exe), &[])?;
        system::wait_until_ready(&child, Duration::from_secs(10));
    }
    Ok(())
}

/// The installed version and whether Salve was already there, after finishing an interrupted switch. The
/// previous Velopack installer left the application without package information.
fn existing(root: &Path, exe: &str) -> Result<(Option<PackageInfo>, bool)> {
    deploy::recover(root)?;
    let current = root.join(CURRENT);
    let installed = PackageInfo::read(&current).ok();
    let used = installed.is_some() || current.join(exe).is_file();
    Ok((installed, used))
}

fn update(helper: &Path, request: UpdateRequest) -> Result<()> {
    let root = helper.parent().context("find the installation")?;
    let current = root.join(CURRENT);
    system::wait_for_process(request.process, Duration::from_secs(15));
    let result = replace(root, &current, &request);
    // Reopen the application even if the update failed. It does not retry the same version by itself.
    let opened = PackageInfo::read(&current)
        .map_err(Into::into)
        .and_then(|info| system::launch(&current.join(info.exe), &request.args));
    result.and(opened.map(|_| ()))
}

fn replace(root: &Path, current: &Path, request: &UpdateRequest) -> Result<()> {
    let installed = PackageInfo::read(current).context("read the installed version")?;
    let Some(_lock) = system::Exclusive::acquire(&installed.id, Duration::from_secs(30))? else {
        bail!("another installation is still running");
    };
    // Check and extract the same bytes. The file could change between two reads.
    let package = std::fs::read(&request.package).context("read the update")?;
    ensure!(sha256(package.as_slice())?.eq_ignore_ascii_case(&request.sha256), "the update is damaged");
    let info = salve_package::peek(package.as_slice())?;
    ensure!(info.id == installed.id, "the update is for {}", info.id);
    ensure!(info.version > installed.version, "version {} is not newer", info.version);
    deploy(root, &info, package.as_slice(), || system::stop_programs(current))?;
    registry::register(root, &info)
}

fn uninstall(helper: &Path) -> Result<()> {
    let root = helper.parent().context("find the installation")?;
    let id = root.file_name().and_then(|name| name.to_str()).filter(|name| is_id(name));
    let id = id.context("this program is not in an installation")?;
    // This deletes a directory. A copy of the helper somewhere else must not delete that place.
    let registered = registry::location(id).is_some_and(|location| Path::new(&location) == root);
    ensure!(registered && self::root(id)? == root, "{} is not an installation", root.display());
    let Some(_lock) = system::Exclusive::acquire(id, Duration::from_secs(30))? else {
        bail!("another installation is still running");
    };

    system::stop_programs(&root.join(CURRENT))?;
    let _com = system::Com::new()?;
    registry::forget(root, id)?;
    shortcut::remove(root, id)?;
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        if !path.file_name().is_some_and(|name| name.eq_ignore_ascii_case(HELPER)) {
            deploy::remove(&path).with_context(|| format!("delete {}", path.display()))?;
        }
    }
    // The application keeps disposable media here. Accounts and preferences stay in %APPDATA%.
    let _ = deploy::remove(&std::env::temp_dir().join(id));
    // Remove the entry last, so Windows can run a failed removal again.
    registry::unregister(id)?;
    system::delete_after_exit(helper, root)
}

/// Whether the disk is full, which the user can fix.
pub(crate) fn is_disk_full(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        let io = cause.downcast_ref::<std::io::Error>().or_else(|| match cause.downcast_ref() {
            Some(PackageError::Io(error)) => Some(error),
            _ => None,
        });
        io.is_some_and(|error| error.kind() == std::io::ErrorKind::StorageFull)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_a_full_disk_through_context() {
        let full = || std::io::Error::from(std::io::ErrorKind::StorageFull);
        assert!(is_disk_full(&anyhow::Error::from(PackageError::Io(full())).context("extract")));
        assert!(is_disk_full(&anyhow::Error::from(full()).context("write")));
        assert!(!is_disk_full(&anyhow::anyhow!("other")));
    }

    #[test]
    fn an_interrupted_switch_or_the_velopack_layout_is_not_a_first_installation() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Salve");
        assert!(!existing(&root, "salve.exe").unwrap().1);

        let previous = root.join("previous");
        std::fs::create_dir_all(&previous).unwrap();
        std::fs::write(previous.join("salve.exe"), "").unwrap();
        let json = r#"{"id":"Salve","version":"1.0.0","exe":"salve.exe"}"#;
        std::fs::write(previous.join(salve_package::INFO), json).unwrap();
        let (installed, used) = existing(&root, "salve.exe").unwrap();
        assert!(used && installed.is_some());

        std::fs::remove_file(root.join(CURRENT).join(salve_package::INFO)).unwrap();
        let (installed, used) = existing(&root, "salve.exe").unwrap();
        assert!(used && installed.is_none());
    }

    #[test]
    fn refuses_to_uninstall_from_other_places() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().join("Downloads");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("photo.jpg"), "").unwrap();
        assert!(uninstall(&root.join(HELPER)).is_err());
        assert!(root.join("photo.jpg").exists());
    }
}
