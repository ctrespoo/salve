//! Salve para Windows.

// Sem console; os testes precisam dele.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod audio;
#[cfg(windows)]
mod files;
#[cfg(windows)]
mod logger;
#[cfg(windows)]
mod media;
#[cfg(windows)]
mod mime;
#[cfg(windows)]
mod notify;
#[cfg(windows)]
mod opus;
#[cfg(windows)]
mod platform;
#[cfg(windows)]
mod recorder;
#[cfg(windows)]
mod settings;
#[cfg(windows)]
mod stretch;
#[cfg(windows)]
mod system;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("O Salve para computador só existe no Windows por enquanto.");
}
