//! Windows toast notifications. Clicking a toast requests the window in the foreground.

use crate::system::set_user_string;
use futures_channel::mpsc::UnboundedSender;
use salve_api::NotificationId;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use std::{
    cell::{OnceCell, RefCell},
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID,
    core::{HSTRING, IInspectable},
};

/// Taskbar and notification identity. The installer writes the same one to the shortcuts.
pub(crate) const IDENTITY: &str = "Salve.Desktop";
/// Keep earlier toasts alive to handle clicks on them.
const KEPT: usize = 20;

pub struct Notifier {
    directory: PathBuf,
    aumid: OnceCell<HSTRING>,
    activate: UnboundedSender<()>,
    selected: Arc<AtomicU32>,
    shown: RefCell<VecDeque<Toast>>,
}

struct Toast {
    notification: ToastNotification,
    handler: i64,
}

impl Drop for Toast {
    fn drop(&mut self) {
        let _ = self.notification.RemoveActivated(self.handler);
    }
}

/// Group windows with the installed shortcut. Call before opening the first window.
pub fn set_identity() {
    // SAFETY: The string lives for the duration of the call.
    if let Err(error) = unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(IDENTITY)) } {
        log::warn!(error:? = error; "Could not set the application identity");
    }
}

/// Register the notification name and icon. They also work without a Start menu shortcut.
fn register(directory: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let icon = directory.join("salve.png");
    fs::create_dir_all(directory)?;
    fs::write(&icon, include_bytes!("../../../design/brand/icon-64.png"))?;
    let key = format!("Software\\Classes\\AppUserModelId\\{IDENTITY}");
    set_user_string(&key, "DisplayName", "Salve")?;
    set_user_string(&key, "IconUri", &icon.to_string_lossy())?;
    Ok(())
}

fn escape(text: &str) -> String {
    text.chars()
        // Drop invalid XML scalars and control characters except line breaks and tabs.
        .filter(|c| (!c.is_control() || matches!(c, '\n' | '\t')) && !matches!(c, '\u{fffe}' | '\u{ffff}'))
        .fold(String::with_capacity(text.len()), |mut out, c| {
            match c {
                '&' => out.push_str("&amp;"),
                '<' => out.push_str("&lt;"),
                '>' => out.push_str("&gt;"),
                '"' => out.push_str("&quot;"),
                _ => out.push(c),
            }
            out
        })
}

/// Salve plays its own notification sound.
fn toast_xml(title: &str, body: &str) -> String {
    let title: String = title.chars().take(100).collect();
    let body: String = body.chars().take(240).collect();
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual>\
         <audio silent=\"true\"/></toast>",
        escape(&title),
        escape(&body)
    )
}

impl Notifier {
    pub fn new(directory: &Path, activate: UnboundedSender<()>) -> Self {
        Self {
            directory: directory.to_owned(),
            aumid: OnceCell::new(),
            activate,
            selected: Arc::default(),
            shown: RefCell::default(),
        }
    }

    // A disabled notification preference or a quiet session should leave the
    // user's registry and icon files alone.
    fn identity(&self) -> &HSTRING {
        self.aumid.get_or_init(|| {
            if let Err(error) = register(&self.directory) {
                log::warn!(error:? = error; "System notifications may be unavailable");
            }
            HSTRING::from(IDENTITY)
        })
    }

    pub fn take_selection(&self) -> Option<NotificationId> {
        NotificationId::new(self.selected.swap(0, Ordering::AcqRel))
    }

    pub fn clear(&self) {
        self.selected.store(0, Ordering::Release);
        let identity = HSTRING::from(IDENTITY);
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&identity);
        for toast in self.shown.borrow_mut().drain(..) {
            if let Ok(handle) = &notifier {
                let _ = handle.Hide(&toast.notification);
            }
        }
        // Toasts from earlier runs can only be reached through the history.
        if let Err(error) =
            ToastNotificationManager::History().and_then(|history| history.ClearWithId(&identity))
        {
            log::warn!(error:? = error; "Could not clear old notifications");
        }
    }

    pub fn show(&self, id: NotificationId, title: &str, body: &str) {
        if let Err(error) = self.try_show(id, title, body) {
            log::warn!(error:? = error; "Could not show system notification");
        }
    }

    fn activation(&self, id: NotificationId) -> TypedEventHandler<ToastNotification, IInspectable> {
        let activate = self.activate.clone();
        let selected = Arc::clone(&self.selected);
        TypedEventHandler::new(move |_, _| {
            // Never put room identifiers or access tokens into the toast XML.
            selected.store(id.get(), Ordering::Release);
            // A missing receiver means the app is closing.
            let _ = activate.unbounded_send(());
            Ok(())
        })
    }

    fn try_show(&self, id: NotificationId, title: &str, body: &str) -> windows::core::Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(toast_xml(title, body)))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        let _ = toast.SetExpiresOnReboot(true);
        let handler = toast.Activated(&self.activation(id))?;
        let toast = Toast { notification: toast, handler };
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(self.identity())?;
        notifier.Show(&toast.notification)?;
        let mut shown = self.shown.borrow_mut();
        shown.push_back(toast);
        if shown.len() > KEPT
            && let Some(old) = shown.pop_front()
        {
            let _ = notifier.Hide(&old.notification);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_activation_wakes_the_window_and_exposes_the_clicked_id_once() -> windows::core::Result<()> {
        let (activate, mut activated) = futures_channel::mpsc::unbounded();
        // Deliberately skip user registration and OS delivery in this test. `clear` would also wipe the
        // notifications of an installed Salve.
        let notifier = Notifier::new(Path::new(""), activate);
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(toast_xml("Bia <3", "Olá \u{fffe}\u{ffff} & ☕")))?;
        let notification = ToastNotification::CreateToastNotification(&xml)?;
        let id = NotificationId::new(71).unwrap();
        let callback = notifier.activation(id);
        let token = notification.Activated(&callback)?;
        assert_eq!(notifier.take_selection(), None);
        callback.Invoke(&notification, None)?;
        assert_eq!(activated.try_recv(), Ok(()));
        assert_eq!(notifier.take_selection(), Some(id));
        assert_eq!(notifier.take_selection(), None);
        notification.RemoveActivated(token)?;
        drop(activated);
        callback.Invoke(&notification, None)?;
        Ok(())
    }

    #[test]
    fn message_text_cannot_break_the_toast() {
        let xml = toast_xml("Bia <3", "a & \"b\"\u{1}</text>");
        assert!(xml.contains("<text>Bia &lt;3</text>"));
        assert!(xml.contains("<text>a &amp; &quot;b&quot;&lt;/text&gt;</text>"));
    }
}
