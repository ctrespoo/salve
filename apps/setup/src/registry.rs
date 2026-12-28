//! Per-user registry values: the entry in Windows Settings and startup at sign-in.

use crate::deploy;
use anyhow::{Context as _, Result};
use salve_package::{CURRENT, HELPER, PackageInfo};
use std::path::Path;
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR},
        System::{
            Registry::{
                HKEY_CURRENT_USER, REG_DWORD, REG_SZ, REG_VALUE_TYPE, RRF_RT_REG_SZ, RegDeleteKeyValueW,
                RegDeleteTreeW, RegGetValueW, RegSetKeyValueW,
            },
            SystemInformation::GetLocalTime,
        },
    },
    core::HSTRING,
};

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Windows records here whether the user turned a startup entry off in Settings or Task Manager.
const RUN_APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// Notification identity that the application registers on first use.
const NOTIFICATIONS: &str = r"Software\Classes\AppUserModelId";
/// Windows ignores longer startup commands.
const RUN_LIMIT: usize = 260;

/// Identity shared with the application for the taskbar, notifications and startup.
pub(crate) fn app_user_model_id(id: &str) -> String {
    format!("{id}.Desktop")
}

fn set(key: &str, name: &str, kind: REG_VALUE_TYPE, data: &[u8]) -> Result<()> {
    let length = u32::try_from(data.len())?;
    // SAFETY: The strings are NUL-terminated and `length` is the size of `data`.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            kind.0,
            Some(data.as_ptr().cast()),
            length,
        )
    }
    .ok()
    .with_context(|| format!("write {key} {name}"))
}

fn set_text(key: &str, name: &str, value: &str) -> Result<()> {
    let data: Vec<u8> = value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    set(key, name, REG_SZ, &data)
}

fn set_number(key: &str, name: &str, value: u32) -> Result<()> {
    set(key, name, REG_DWORD, &value.to_le_bytes())
}

fn text(key: &str, name: &str) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut bytes = size_of_val(&buffer) as u32;
    // SAFETY: The strings are NUL-terminated and `bytes` is the size of the writable buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    status.is_ok().then_some(())?;
    String::from_utf16(buffer.get(..bytes as usize / 2)?.strip_suffix(&[0])?).ok()
}

fn ignore_missing(status: WIN32_ERROR) -> Result<()> {
    if status == ERROR_FILE_NOT_FOUND { Ok(()) } else { Ok(status.ok()?) }
}

fn delete_value(key: &str, name: &str) -> Result<()> {
    // SAFETY: The strings are NUL-terminated and live for the duration of the call.
    ignore_missing(unsafe {
        RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name))
    })
    .with_context(|| format!("delete {key} {name}"))
}

fn delete_key(key: &str) -> Result<()> {
    // SAFETY: The string is NUL-terminated and lives for the duration of the call.
    ignore_missing(unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) })
        .with_context(|| format!("delete {key}"))
}

/// Add or refresh the application in Windows Settings.
pub(crate) fn register(root: &Path, info: &PackageInfo) -> Result<()> {
    let key = format!(r"{UNINSTALL}\{}", info.id);
    let helper = format!("\"{}\" uninstall", root.join(HELPER).display());
    let current = root.join(CURRENT);
    // SAFETY: The function has no preconditions.
    let today = unsafe { GetLocalTime() };
    for (name, value) in [
        ("DisplayName", info.id.as_str()),
        ("DisplayVersion", &info.version.to_string()),
        ("DisplayIcon", &current.join(&info.exe).display().to_string()),
        ("Publisher", "Salve"),
        ("URLInfoAbout", env!("CARGO_PKG_REPOSITORY")),
        ("InstallLocation", &root.display().to_string()),
        ("InstallDate", &format!("{:04}{:02}{:02}", today.wYear, today.wMonth, today.wDay)),
        ("UninstallString", &helper),
        ("QuietUninstallString", &format!("{helper} --silent")),
    ] {
        set_text(&key, name, value)?;
    }
    set_number(&key, "EstimatedSize", u32::try_from(deploy::size(root) / 1024).unwrap_or(u32::MAX))?;
    set_number(&key, "NoModify", 1)?;
    set_number(&key, "NoRepair", 1)
}

fn startup_command(root: &Path, info: &PackageInfo) -> Option<String> {
    let command = format!("\"{}\" --background", root.join(CURRENT).join(&info.exe).display());
    (command.encode_utf16().count() <= RUN_LIMIT).then_some(command)
}

/// Open the application at sign-in. The user can turn this off in the application or in Windows.
pub(crate) fn enable_startup(root: &Path, info: &PackageInfo) -> Result<()> {
    match startup_command(root, info) {
        Some(command) => set_text(RUN, &app_user_model_id(&info.id), &command),
        None => Ok(()),
    }
}

/// Remove everything that refers to this installation except its entry in Windows Settings.
pub(crate) fn forget(root: &Path, id: &str) -> Result<()> {
    let name = app_user_model_id(id);
    let prefix = format!("\"{}\\", root.join(CURRENT).display()).to_lowercase();
    if text(RUN, &name).is_some_and(|command| command.to_lowercase().starts_with(&prefix)) {
        delete_value(RUN, &name)?;
        delete_value(RUN_APPROVED, &name)?;
    }
    delete_key(&format!(r"{NOTIFICATIONS}\{name}"))
}

pub(crate) fn unregister(id: &str) -> Result<()> {
    delete_key(&format!(r"{UNINSTALL}\{id}"))
}

/// Installation directory recorded in Windows Settings.
pub(crate) fn location(id: &str) -> Option<String> {
    text(&format!(r"{UNINSTALL}\{id}"), "InstallLocation")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_matches_the_preference_in_the_application() {
        let info = PackageInfo::parse(br#"{"id":"Salve","version":"1.0.0","exe":"salve.exe"}"#).unwrap();
        assert_eq!(
            startup_command(Path::new(r"C:\Uma pasta\Salve"), &info).as_deref(),
            Some(r#""C:\Uma pasta\Salve\current\salve.exe" --background"#)
        );
        assert_eq!(startup_command(Path::new(&"x".repeat(260)), &info), None);
        assert_eq!(app_user_model_id("Salve"), "Salve.Desktop");
    }
}
