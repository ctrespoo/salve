//! Avisos (toasts) do Windows. Clicar em um deles pede a janela à frente.

use crate::system::set_user_string;
use futures_channel::mpsc::UnboundedSender;
use std::{cell::RefCell, collections::VecDeque, fs, path::Path};
use windows::{
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    Win32::{
        System::Com::CoTaskMemFree,
        UI::Shell::{GetCurrentProcessExplicitAppUserModelID, SetCurrentProcessExplicitAppUserModelID},
    },
    core::{HSTRING, IInspectable},
};

/// Identidade usada quando o instalador não definiu uma.
const DEFAULT_AUMID: &str = "Salve.Desktop";
/// Avisos antigos guardados para que o clique neles ainda funcione.
const KEPT: usize = 20;

pub struct Notifier {
    aumid: HSTRING,
    activate: UnboundedSender<()>,
    shown: RefCell<VecDeque<ToastNotification>>,
}

fn explicit_aumid() -> Option<HSTRING> {
    // SAFETY: a API devolve um texto alocado que é copiado e liberado uma vez.
    unsafe {
        let raw = GetCurrentProcessExplicitAppUserModelID().ok()?;
        let text = raw.to_hstring();
        CoTaskMemFree(Some(raw.0.cast_const().cast()));
        (!text.is_empty()).then_some(text)
    }
}

/// Cadastra o nome e o ícone mostrados nos avisos de um aplicativo sem atalho no menu Iniciar.
fn register(aumid: &str, directory: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let icon = directory.join("salve.png");
    fs::create_dir_all(directory)?;
    fs::write(&icon, include_bytes!("../../../design/marca/icone-64.png"))?;
    let key = format!("Software\\Classes\\AppUserModelId\\{aumid}");
    set_user_string(&key, "DisplayName", "Salve")?;
    set_user_string(&key, "IconUri", &icon.to_string_lossy())?;
    // SAFETY: o texto vive durante a chamada.
    unsafe { SetCurrentProcessExplicitAppUserModelID(&HSTRING::from(aumid))? };
    Ok(())
}

fn escape(text: &str) -> String {
    text.chars()
        // Caracteres de controle são inválidos em XML.
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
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

/// O som fica por conta do próprio Salve.
fn toast_xml(title: &str, body: &str) -> String {
    let body: String = body.chars().take(240).collect();
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual>\
         <audio silent=\"true\"/></toast>",
        escape(title),
        escape(&body)
    )
}

impl Notifier {
    pub fn new(directory: &Path, activate: UnboundedSender<()>) -> Self {
        // O instalador (Velopack) já define a identidade, ligada ao atalho.
        let aumid = explicit_aumid().unwrap_or_else(|| {
            if let Err(error) = register(DEFAULT_AUMID, directory) {
                log::warn!("avisos podem não aparecer: {error}");
            }
            HSTRING::from(DEFAULT_AUMID)
        });
        Self { aumid, activate, shown: RefCell::default() }
    }

    pub fn show(&self, title: &str, body: &str) {
        if let Err(error) = self.try_show(title, body) {
            log::warn!("não foi possível mostrar o aviso: {error}");
        }
    }

    fn try_show(&self, title: &str, body: &str) -> windows::core::Result<()> {
        let xml = XmlDocument::new()?;
        xml.LoadXml(&HSTRING::from(toast_xml(title, body)))?;
        let toast = ToastNotification::CreateToastNotification(&xml)?;
        let activate = self.activate.clone();
        toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
            // Sem leitor o aplicativo já está fechando.
            let _ = activate.unbounded_send(());
            Ok(())
        }))?;
        ToastNotificationManager::CreateToastNotifierWithId(&self.aumid)?.Show(&toast)?;
        let mut shown = self.shown.borrow_mut();
        shown.push_back(toast);
        if shown.len() > KEPT {
            shown.pop_front();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_text_cannot_break_the_toast() {
        let xml = toast_xml("Bia <3", "a & \"b\"\u{1}</text>");
        assert!(xml.contains("<text>Bia &lt;3</text>"));
        assert!(xml.contains("<text>a &amp; &quot;b&quot;&lt;/text&gt;</text>"));
    }
}
