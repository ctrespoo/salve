//! Salve for Windows.

// Keep the console for tests and the stdin driver.
#![cfg_attr(all(windows, not(any(test, feature = "driver"))), windows_subsystem = "windows")]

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
mod startup;
#[cfg(windows)]
mod stretch;
#[cfg(windows)]
mod system;
#[cfg(windows)]
mod tray;
#[cfg(windows)]
mod window;

#[cfg(windows)]
fn main() {
    app::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The desktop client currently supports Windows only.");
}
