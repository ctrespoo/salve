//! Installs, updates and uninstalls Salve for the current Windows user.
//!
//! The same program has two names. `Salve-win-Setup.exe` carries a package and installs it when opened. The
//! copy without a package stays in the installation as `Update.exe`.

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod command;
#[cfg(windows)]
mod deploy;
#[cfg(windows)]
mod registry;
#[cfg(windows)]
mod run;
#[cfg(windows)]
mod scene;
#[cfg(windows)]
mod screen;
#[cfg(windows)]
mod shortcut;
#[cfg(windows)]
mod system;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    run::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("The installer supports Windows only.");
}
