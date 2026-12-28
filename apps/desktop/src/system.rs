//! Windows theme, link handling and single-instance services.

use crate::window::Window;
use futures_channel::mpsc::UnboundedSender;
use raw_window_handle::{RawWindowHandle, Win32WindowHandle};
use std::{ffi::OsStr, num::NonZero, path::Path, thread};
use url::Url;
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
        Globalization::GetUserDefaultLocaleName,
        System::{
            Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW},
            Threading::{CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject},
        },
        UI::{
            Input::KeyboardAndMouse::GetActiveWindow,
            Shell::ShellExecuteW,
            WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL},
        },
    },
    core::{HSTRING, PCWSTR, w},
};

/// User's BCP 47 locale including region, without the Win32 NUL terminator.
pub(super) fn locale() -> Option<String> {
    let mut name = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
    // SAFETY: the projected function receives the capacity of our writable UTF-16 slice.
    let written = usize::try_from(unsafe { GetUserDefaultLocaleName(&mut name) }).ok()?;
    String::from_utf16(name.get(..written.checked_sub(1)?)?).ok()
}

pub fn prefers_dark() -> Option<bool> {
    let mut light = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: The destination is a `u32` and `size` specifies its exact size.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    result.is_ok().then_some(light == 0)
}

/// Write a string under `HKEY_CURRENT_USER`, creating the key if needed.
pub fn set_user_string(key: &str, name: &str, value: &str) -> windows::core::Result<()> {
    let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let bytes = u32::try_from(data.len() * 2).unwrap_or(0);
    // SAFETY: The strings are NUL-terminated and `bytes` is the size of `data`.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            &HSTRING::from(name),
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            bytes,
        )
    }
    .ok()
}

/// Active Salve window to use as the owner of system dialogs.
pub fn active_window() -> Option<Window> {
    // SAFETY: The query has no preconditions.
    let window = unsafe { GetActiveWindow() };
    NonZero::new(window.0 as isize).map(|hwnd| Window(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd))))
}

/// Allow only browser and mail links. A received link must not launch arbitrary programs.
pub fn allowed_url(url: &str) -> Option<Url> {
    let parsed = Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https" | "mailto").then_some(parsed)
}

fn shell_open(target: &OsStr) {
    let target = HSTRING::from(target);
    // SAFETY: All strings live for the duration of the call.
    let result =
        unsafe { ShellExecuteW(None, w!("open"), &target, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    // The API reserves values up to 32 for error codes.
    if result.0 as usize <= 32 {
        log::warn!(code = result.0 as usize; "Windows could not open the target");
    }
}

pub fn open_url(url: &str) {
    match allowed_url(url) {
        Some(url) => shell_open(OsStr::new(url.as_str())),
        None => log::warn!("Rejected unsupported external address"),
    }
}

/// Open a file written by Salve with the default application.
pub fn open_file(path: &Path) {
    shell_open(path.as_os_str());
}

/// Keep these objects alive until the OS closes them on process exit.
pub struct Instance {
    _mutex: HANDLE,
}

/// Return `None` after activating an existing instance in this Windows session. Later launches send
/// requests through `activate`.
pub fn single_instance(name: &str, activate: UnboundedSender<()>) -> windows::core::Result<Option<Instance>> {
    // SAFETY: Valid names. Both handles stay open until the process exits.
    let (mutex, existed, event) = unsafe {
        let mutex = CreateMutexW(None, false, &HSTRING::from(format!("Local\\{name}.instance")))?;
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        let event = CreateEventW(None, false, false, &HSTRING::from(format!("Local\\{name}.activate")))?;
        (mutex, existed, event)
    };
    if existed {
        // SAFETY: `event` is valid. Grant foreground permission so the other process can raise its window.
        unsafe {
            if let Err(error) = AllowSetForegroundWindow(ASFW_ANY) {
                log::warn!(error:? = error; "Could not grant permission to raise the other window");
            }
            SetEvent(event)?;
        }
        return Ok(None);
    }
    let event = event.0 as usize;
    let spawned = thread::Builder::new().name("salve-instance".into()).spawn(move || {
        let event = HANDLE(event as *mut _);
        // SAFETY: The event stays open for the life of this process.
        while unsafe { WaitForSingleObject(event, INFINITE) } == WAIT_OBJECT_0 {
            if activate.unbounded_send(()).is_err() {
                break;
            }
        }
    });
    if let Err(error) = spawned {
        log::warn!(error:? = error; "New launches cannot activate the existing window");
    }
    Ok(Some(Instance { _mutex: mutex }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_web_and_mail_links_open() {
        assert!(allowed_url("https://matrix.to/#/x").is_some());
        assert!(allowed_url("mailto:a@b.c").is_some());
        for url in
            ["file:///C:/Windows/System32/calc.exe", "ms-settings:", "C:\\a.exe", "javascript:alert(1)", "/x"]
        {
            assert!(allowed_url(url).is_none(), "{url}");
        }
    }

    #[test]
    fn second_instance_is_refused_and_wakes_the_first() {
        let name = format!("Salve.test.{}", std::process::id());
        let (sender, mut receiver) = futures_channel::mpsc::unbounded();
        let first = single_instance(&name, sender.clone()).unwrap();
        assert!(first.is_some());
        assert!(single_instance(&name, sender).unwrap().is_none());
        let woke = (0..200).any(|_| {
            thread::sleep(std::time::Duration::from_millis(10));
            receiver.try_recv().is_ok()
        });
        assert!(woke, "the first instance was not notified");
    }
}
