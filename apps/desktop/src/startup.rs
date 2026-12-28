//! Per-user startup at Windows sign-in. The installer turns it on and removes it. Never overwrite a different
//! installation's entry.

use crate::system;
use std::path::Path;
use windows::{
    Win32::{
        Foundation::ERROR_FILE_NOT_FOUND,
        System::Registry::{
            HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW,
        },
    },
    core::HSTRING,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Windows records here whether the user turned a startup entry off in Settings or Task Manager.
const RUN_APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const NAME: &str = "Salve.Desktop";

fn command_for(exe: &Path) -> Option<String> {
    if !exe.is_absolute() {
        return None;
    }
    let path = exe.to_str()?;
    if path.contains(['"', '\0']) {
        return None;
    }
    let command = format!("\"{path}\" --background");
    (command.encode_utf16().count() <= 260).then_some(command)
}

fn command() -> Option<String> {
    if std::env::var_os("SALVE_HOME").is_some() {
        return None;
    }
    command_for(&std::env::current_exe().ok()?)
}

// A missing entry is editable. An inaccessible key or another command is left alone.
fn state(command: &str) -> Option<bool> {
    let mut buffer = [0u16; 261];
    let mut bytes = size_of_val(&buffer) as u32;
    // SAFETY: strings are terminated and the size in bytes exactly matches the writable buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN),
            &HSTRING::from(NAME),
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Some(false);
    }
    if !status.is_ok() {
        return None;
    }
    let stored = buffer.get(..bytes as usize / 2)?.strip_suffix(&[0])?;
    stored.iter().copied().eq(command.encode_utf16()).then(|| !turned_off())
}

/// The first byte of the approval record is odd for an entry that Windows will not start.
fn turned_off() -> bool {
    let mut record = [0u8; 12];
    let mut bytes = size_of_val(&record) as u32;
    // SAFETY: strings are terminated and the size in bytes exactly matches the writable buffer.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(RUN_APPROVED),
            &HSTRING::from(NAME),
            RRF_RT_REG_BINARY,
            None,
            Some(record.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    };
    status.is_ok() && bytes > 0 && record[0] & 1 != 0
}

/// Forget that the user turned the entry off in Windows, so that it starts again.
fn approve() -> windows::core::Result<()> {
    // SAFETY: the strings are terminated and name a single value of this user.
    let status =
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_APPROVED), &HSTRING::from(NAME)) };
    if status == ERROR_FILE_NOT_FOUND { Ok(()) } else { status.ok() }
}

pub(super) fn enabled() -> Option<bool> {
    state(&command()?)
}

pub(super) fn set_enabled(on: bool) -> bool {
    let Some(command) = command() else { return false };
    let Some(current) = state(&command) else { return false };
    if current == on {
        return true;
    }
    let result = if on {
        system::set_user_string(RUN, NAME, &command).and_then(|()| approve())
    } else {
        // SAFETY: delete the single named value for this user, after checking the exact command.
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN), &HSTRING::from(NAME)) }.ok()
    };
    if let Err(error) = result {
        log::warn!(error:? = error; "Could not update the Windows sign-in preference");
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_quotes_absolute_executable_and_respects_windows_limit() {
        assert_eq!(
            command_for(Path::new(r"C:\App com espaço\salve.exe")).as_deref(),
            Some(r#""C:\App com espaço\salve.exe" --background"#)
        );
        assert_eq!(command_for(Path::new("salve.exe")), None);
        assert_eq!(command_for(Path::new(&format!(r"C:\{}\salve.exe", "x".repeat(250)))), None);
        assert_eq!(command_for(Path::new("C:\\dir\"\\salve.exe")), None);
    }
}
