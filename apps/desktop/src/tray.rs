//! The main window owns its notification icon and handles callbacks on the UI thread.
//! When Explorer is unavailable, closing the last window must still exit normally.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use salve_api::AppBadge;
use salve_i18n::Language;
use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{
                DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
                NOTIFY_ICON_MESSAGE, NOTIFYICONDATAW, RemoveWindowSubclass, SetWindowSubclass,
                Shell_NotifyIconW,
            },
            WindowsAndMessaging::{
                AppendMenuW, CreatePopupMenu, DestroyMenu, GetCursorPos, IsIconic, LoadIconW, MF_STRING,
                PostMessageW, RegisterWindowMessageW, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow,
                ShowWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CLOSE, WM_LBUTTONUP,
                WM_NCDESTROY, WM_NULL, WM_RBUTTONUP,
            },
        },
    },
    core::{HSTRING, PCWSTR, w},
};

const CALLBACK: u32 = WM_APP + 0x51a;
const ICON_ID: u32 = 1;
const SUBCLASS: usize = 0x5341_4c56;
const OPEN: usize = 1;
const QUIT: usize = 2;
const TOGGLE_QUIET: usize = 3;

#[derive(Clone, Copy)]
struct Tray {
    window: HWND,
    language: Language,
    taskbar_created: u32,
    /// The user's choice. It outlives the icon when Explorer is unavailable.
    wanted: bool,
    /// Whether Explorer holds the icon. Closing hides the window only then.
    shown: bool,
    badge: AppBadge,
    quiet_toggle: bool,
}

thread_local! {
    static TRAY: Cell<Option<Tray>> = const { Cell::new(None) };
}

pub(super) fn attach(window: &impl HasWindowHandle, language: Language, enabled: bool, background: bool) {
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else { return };
    // SAFETY: the live main window belongs to this thread. WM_NCDESTROY clears the handle.
    if unsafe { hook(HWND(raw.hwnd.get() as *mut _), language) } && enabled {
        // Explorer may still be starting at sign-in. Its broadcast adds the icon then.
        if let Some(tray) = TRAY.get() {
            TRAY.set(Some(Tray { wanted: true, ..tray }));
        }
        if set_enabled(true) && background {
            hide();
        }
    }
}

unsafe fn hook(window: HWND, language: Language) -> bool {
    // SAFETY: the caller supplies a live window on its owner thread. No user pointer is retained.
    let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
    if taskbar_created == 0 || TRAY.get().is_some()
        // SAFETY: the subclass is removed at destruction and only uses thread-local data.
        || !unsafe { SetWindowSubclass(window, Some(callback), SUBCLASS, 0) }.as_bool()
    {
        log::warn!("Could not attach the notification area menu");
        return false;
    }
    TRAY.set(Some(Tray {
        window,
        language,
        taskbar_created,
        wanted: false,
        shown: false,
        badge: AppBadge::Clear,
        quiet_toggle: false,
    }));
    true
}

pub(super) fn enabled() -> Option<bool> {
    TRAY.get().map(|tray| tray.shown)
}

pub(super) fn set_language(language: Language) {
    if let Some(tray) = TRAY.get() {
        update(Tray { language, ..tray });
    }
}

pub(super) fn set_badge(badge: AppBadge) {
    if let Some(tray) = TRAY.get().filter(|tray| tray.badge != badge) {
        update(Tray { badge, ..tray });
    }
}

fn update(tray: Tray) {
    TRAY.set(Some(tray));
    if tray.shown && !icon(tray, NIM_MODIFY) && !icon(tray, NIM_ADD) {
        // A lost Explorer icon must never leave an invisible, unreachable app.
        TRAY.set(Some(Tray { shown: false, ..tray }));
        reveal();
    }
}

pub(super) fn take_quiet_toggle() -> bool {
    let Some(tray) = TRAY.get().filter(|tray| tray.quiet_toggle) else { return false };
    TRAY.set(Some(Tray { quiet_toggle: false, ..tray }));
    true
}

fn toggle_quiet() {
    if let Some(tray) = TRAY.get() {
        TRAY.set(Some(Tray { quiet_toggle: !tray.quiet_toggle, ..tray }));
    }
}

fn tooltip(tray: Tray) -> String {
    match tray.badge {
        AppBadge::Clear => "Salve".into(),
        AppBadge::Paused => format!("Salve · {}", tray.language.texts().dnd_active),
        AppBadge::Unread(n) => format!("({n}) Salve"),
    }
}

fn icon(tray: Tray, action: NOTIFY_ICON_MESSAGE) -> bool {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: tray.window,
        uID: ICON_ID,
        ..Default::default()
    };
    // SAFETY: the notification ID belongs to the live main window. The executable's
    // shared icon is resource 1 in salve.rc and is never freed by the caller.
    unsafe {
        if action == NIM_DELETE {
            return Shell_NotifyIconW(NIM_DELETE, &data).as_bool();
        }
        data.uFlags = NIF_TIP;
        if action == NIM_ADD {
            let Ok(module) = GetModuleHandleW(None) else { return false };
            let Ok(image) = LoadIconW(Some(module.into()), PCWSTR(std::ptr::without_provenance(1))) else {
                return false;
            };
            data.hIcon = image;
            data.uFlags |= NIF_ICON | NIF_MESSAGE;
            data.uCallbackMessage = CALLBACK;
        }
        let mut end = 0;
        for ch in tooltip(tray).chars() {
            if end + ch.len_utf16() >= data.szTip.len() {
                break;
            }
            end += ch.encode_utf16(&mut data.szTip[end..]).len();
        }
        Shell_NotifyIconW(action, &data).as_bool()
    }
}

pub(super) fn set_enabled(enabled: bool) -> bool {
    let Some(tray) = TRAY.get() else { return false };
    if enabled != tray.shown && !icon(tray, if enabled { NIM_ADD } else { NIM_DELETE }) && enabled {
        log::warn!("Explorer did not accept the notification icon");
        return false;
    }
    TRAY.set(Some(Tray { wanted: enabled, shown: enabled, ..tray }));
    true
}

pub(super) fn hide() -> bool {
    let Some(tray) = TRAY.get().filter(|tray| tray.shown) else { return false };
    // SAFETY: the thread-local window stays valid until its WM_NCDESTROY callback.
    unsafe {
        let _ = ShowWindow(tray.window, SW_HIDE);
    }
    true
}

pub(super) fn reveal() {
    let Some(tray) = TRAY.get() else { return };
    // SAFETY: only the owner thread can read the live handle.
    unsafe {
        let command = if IsIconic(tray.window).as_bool() { SW_RESTORE } else { SW_SHOW };
        let _ = ShowWindow(tray.window, command);
        let _ = SetForegroundWindow(tray.window);
    }
}

fn menu(tray: Tray) {
    let labels = tray.language.texts();
    let quiet = if tray.badge == AppBadge::Paused { labels.dnd_end } else { labels.tray_pause };
    // SAFETY: the window is alive for the callback, strings are copied by AppendMenuW,
    // and the menu is destroyed on both cancellation and selection.
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let mut point = POINT::default();
        let ready = AppendMenuW(menu, MF_STRING, OPEN, &HSTRING::from(labels.tray_open)).is_ok()
            && AppendMenuW(menu, MF_STRING, TOGGLE_QUIET, &HSTRING::from(quiet)).is_ok()
            && AppendMenuW(menu, MF_STRING, QUIT, &HSTRING::from(labels.tray_quit)).is_ok()
            && GetCursorPos(&mut point).is_ok();
        let choice = if ready {
            let _ = SetForegroundWindow(tray.window);
            TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, None, tray.window, None).0
                as usize
        } else {
            0
        };
        let _ = DestroyMenu(menu);
        if TRAY.get().is_none_or(|current| current.window != tray.window) {
            return;
        }
        let _ = PostMessageW(Some(tray.window), WM_NULL, WPARAM(0), LPARAM(0));
        match choice {
            OPEN => reveal(),
            TOGGLE_QUIET => toggle_quiet(),
            QUIT => {
                set_enabled(false);
                if PostMessageW(Some(tray.window), WM_CLOSE, WPARAM(0), LPARAM(0)).is_err() {
                    reveal();
                }
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn callback(
    window: HWND,
    message: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if let Some(tray) = TRAY.get().filter(|tray| tray.window == window) {
        match message {
            WM_CLOSE if hide() => return LRESULT(0),
            CALLBACK if tray.shown && w.0 == ICON_ID as usize => {
                match l.0 as u32 {
                    WM_LBUTTONUP => reveal(),
                    WM_RBUTTONUP => menu(tray),
                    _ => {}
                }
                return LRESULT(0);
            }
            // Sent when Explorer starts, and on DPI changes while the icon is still registered.
            msg if msg == tray.taskbar_created && tray.wanted => update(Tray { shown: true, ..tray }),
            WM_NCDESTROY => {
                TRAY.set(None);
                if tray.shown {
                    icon(tray, NIM_DELETE);
                }
                // SAFETY: this is our installed subclass and the original identifier.
                unsafe {
                    let _ = RemoveWindowSubclass(window, Some(callback), id);
                }
            }
            _ => {}
        }
    }
    // SAFETY: forward the unchanged callback arguments to the next window procedure.
    unsafe { DefSubclassProc(window, message, w, l) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, IsWindow, IsWindowVisible, SendMessageW, WINDOW_EX_STYLE, WS_POPUP,
    };

    #[test]
    #[ignore = "requires a Windows desktop with Explorer"]
    fn close_hides_only_with_a_working_icon() -> windows::core::Result<()> {
        // SAFETY: this test owns the small disposable window, whose default procedure
        // destroys it synchronously on the final WM_CLOSE. No user data is referenced.
        unsafe {
            let window = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Salve tray test"),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )?;
            assert!(hook(window, Language::EN));
            assert!(!hide());
            assert!(set_enabled(true));
            set_badge(AppBadge::Unread(std::num::NonZeroU32::new(42).unwrap()));
            assert_eq!(tooltip(TRAY.get().unwrap()), "(42) Salve");
            toggle_quiet();
            assert!(take_quiet_toggle());
            assert!(!take_quiet_toggle());
            set_badge(AppBadge::Paused);
            assert!(tooltip(TRAY.get().unwrap()).contains(Language::EN.texts().dnd_active));
            set_badge(AppBadge::Clear);
            assert_eq!(tooltip(TRAY.get().unwrap()), "Salve");
            let _ = ShowWindow(window, SW_SHOW);
            SendMessageW(window, WM_CLOSE, None, None);
            assert!(IsWindow(Some(window)).as_bool());
            assert!(!IsWindowVisible(window).as_bool());
            // A DPI change repeats the broadcast while the icon is still registered.
            let taskbar_created = TRAY.get().unwrap().taskbar_created;
            SendMessageW(window, taskbar_created, None, None);
            assert_eq!(enabled(), Some(true));
            assert!(!IsWindowVisible(window).as_bool());
            // A lost icon comes back while the user still wants it.
            TRAY.set(TRAY.get().map(|tray| Tray { shown: false, ..tray }));
            SendMessageW(window, taskbar_created, None, None);
            assert_eq!(enabled(), Some(true));
            SendMessageW(
                window,
                CALLBACK,
                Some(WPARAM(ICON_ID as usize)),
                Some(LPARAM(WM_LBUTTONUP as isize)),
            );
            assert!(IsWindowVisible(window).as_bool());
            assert!(set_enabled(false));
            SendMessageW(window, WM_CLOSE, None, None);
            assert!(!IsWindow(Some(window)).as_bool());
            assert!(enabled().is_none());
        }
        Ok(())
    }
}
