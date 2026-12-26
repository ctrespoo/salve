//! Chamadas ao Windows: tema, links, instância única.

use crate::{logger::redact, window::Window};
use futures_channel::mpsc::UnboundedSender;
use raw_window_handle::{RawWindowHandle, Win32WindowHandle};
use std::{ffi::OsStr, num::NonZero, path::Path, thread};
use url::Url;
use windows::{
    Win32::{
        Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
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

pub fn prefers_dark() -> Option<bool> {
    let mut light = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: o destino é um `u32` e `size` informa exatamente esse tamanho.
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

/// Grava um texto em `HKEY_CURRENT_USER`, criando a chave.
pub fn set_user_string(key: &str, name: &str, value: &str) -> windows::core::Result<()> {
    let data: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let bytes = u32::try_from(data.len() * 2).unwrap_or(0);
    // SAFETY: os textos são terminados em zero e `bytes` é o tamanho de `data`.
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

/// A janela do Salve que está em uso, para os diálogos terem dono.
pub fn active_window() -> Option<Window> {
    // SAFETY: a consulta não tem pré-condições.
    let window = unsafe { GetActiveWindow() };
    NonZero::new(window.0 as isize).map(|hwnd| Window(RawWindowHandle::Win32(Win32WindowHandle::new(hwnd))))
}

/// Só endereços que abrem um navegador ou o e-mail: um link recebido não pode iniciar programas.
pub fn allowed_url(url: &str) -> Option<Url> {
    let parsed = Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https" | "mailto").then_some(parsed)
}

fn shell_open(target: &OsStr) {
    let target = HSTRING::from(target);
    // SAFETY: todos os textos vivem durante a chamada.
    let result =
        unsafe { ShellExecuteW(None, w!("open"), &target, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    // Por convenção da API, valores até 32 são códigos de erro.
    if result.0 as usize <= 32 {
        log::warn!("o Windows não abriu o destino: código {}", result.0 as usize);
    }
}

pub fn open_url(url: &str) {
    match allowed_url(url) {
        Some(url) => shell_open(OsStr::new(url.as_str())),
        None => log::warn!("endereço recusado: {}", redact(url)),
    }
}

/// Abre no programa padrão um arquivo que o próprio Salve gravou.
pub fn open_file(path: &Path) {
    shell_open(path.as_os_str());
}

/// Mantida enquanto o aplicativo roda. O sistema fecha os objetos quando o processo termina.
pub struct Instance {
    _mutex: HANDLE,
}

/// `None` quando já há um Salve aberto nesta sessão do Windows; ele é chamado à frente.
/// Os pedidos das próximas aberturas chegam por `activate`.
pub fn single_instance(name: &str, activate: UnboundedSender<()>) -> windows::core::Result<Option<Instance>> {
    // SAFETY: nomes válidos; os identificadores ficam abertos até o fim do processo.
    let (mutex, existed, event) = unsafe {
        let mutex = CreateMutexW(None, false, &HSTRING::from(format!("Local\\{name}.instance")))?;
        let existed = GetLastError() == ERROR_ALREADY_EXISTS;
        let event = CreateEventW(None, false, false, &HSTRING::from(format!("Local\\{name}.activate")))?;
        (mutex, existed, event)
    };
    if existed {
        // SAFETY: `event` é válido. A permissão deixa a outra instância vir para a frente.
        unsafe {
            if let Err(error) = AllowSetForegroundWindow(ASFW_ANY) {
                log::warn!("sem permissão para trazer a outra janela: {error}");
            }
            SetEvent(event)?;
        }
        return Ok(None);
    }
    let event = event.0 as usize;
    let spawned = thread::Builder::new().name("salve-instancia".into()).spawn(move || {
        let event = HANDLE(event as *mut _);
        // SAFETY: o evento nunca é fechado enquanto o processo existe.
        while unsafe { WaitForSingleObject(event, INFINITE) } == WAIT_OBJECT_0 {
            if activate.unbounded_send(()).is_err() {
                break;
            }
        }
    });
    if let Err(error) = spawned {
        log::warn!("segundas aberturas não trarão a janela à frente: {error}");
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
        assert!(woke, "a primeira instância não foi avisada");
    }
}
