//! Start menu and desktop shortcuts.

use crate::{registry::app_user_model_id, system::known_folder};
use anyhow::{Context as _, Result};
use salve_package::{CURRENT, PackageInfo};
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Storage::EnhancedStorage::PKEY_AppUserModel_ID,
        System::Com::{
            CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ, StructuredStorage::PROPVARIANT,
        },
        UI::Shell::{
            FOLDERID_Desktop, FOLDERID_Profile, FOLDERID_Programs, IShellLinkW,
            PropertiesSystem::IPropertyStore, SLGP_RAWPATH, ShellLink,
        },
    },
    core::{HSTRING, Interface as _},
};

fn places(id: &str) -> Result<[PathBuf; 2]> {
    let name = format!("{id}.lnk");
    Ok([known_folder(&FOLDERID_Programs)?.join(&name), known_folder(&FOLDERID_Desktop)?.join(&name)])
}

/// Create the Start menu shortcut and, if requested, the one on the desktop.
pub(crate) fn create(root: &Path, info: &PackageInfo, desktop: bool) -> Result<()> {
    let exe = root.join(CURRENT).join(&info.exe);
    // Programs opened by the application inherit its working directory. Inside the installation they would
    // block the next update.
    let directory = known_folder(&FOLDERID_Profile)?;
    for path in places(&info.id)?.iter().take(if desktop { 2 } else { 1 }) {
        write(path, &exe, &directory, &app_user_model_id(&info.id))
            .with_context(|| format!("create {}", path.display()))?;
    }
    Ok(())
}

/// Delete the shortcuts that open this installation. Keep others with the same name.
pub(crate) fn remove(root: &Path, id: &str) -> Result<()> {
    for path in places(id)? {
        if path.is_file() && target(&path).is_ok_and(|target| target.starts_with(root)) {
            std::fs::remove_file(&path).with_context(|| format!("delete {}", path.display()))?;
        }
    }
    Ok(())
}

fn write(path: &Path, exe: &Path, directory: &Path, identity: &str) -> Result<()> {
    let exe = HSTRING::from(exe);
    // SAFETY: COM is initialized on this thread. All strings live for the duration of each call.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&exe)?;
        link.SetWorkingDirectory(&HSTRING::from(directory))?;
        link.SetIconLocation(&exe, 0)?;
        let properties: IPropertyStore = link.cast()?;
        properties.SetValue(&PKEY_AppUserModel_ID, &PROPVARIANT::from(identity))?;
        properties.Commit()?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(path), true)?;
    }
    Ok(())
}

fn target(path: &Path) -> Result<PathBuf> {
    let mut buffer = [0u16; 1024];
    // SAFETY: COM is initialized on this thread. The shell receives the capacity of the writable buffer.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistFile>()?.Load(&HSTRING::from(path), STGM_READ)?;
        link.GetPath(&mut buffer, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)?;
    }
    let length = buffer.iter().position(|unit| *unit == 0).unwrap_or(buffer.len());
    Ok(String::from_utf16(&buffer[..length])?.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::Com;

    #[test]
    fn shortcut_keeps_its_target_and_identity() {
        let _com = Com::new().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("Prévia.lnk");
        let exe = std::env::current_exe().unwrap();
        write(&path, &exe, directory.path(), "Probe.Desktop").unwrap();
        assert_eq!(target(&path).unwrap(), exe);
        // SAFETY: COM is initialized on this thread and the strings outlive the calls.
        let identity = unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.cast::<IPersistFile>().unwrap().Load(&HSTRING::from(path.as_path()), STGM_READ).unwrap();
            link.cast::<IPropertyStore>().unwrap().GetValue(&PKEY_AppUserModel_ID).unwrap()
        };
        assert_eq!(identity.to_string(), "Probe.Desktop");
    }
}
