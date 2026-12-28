//! Automatic Windows updates using Velopack and a minisign-signed feed.
//!
//! Call the bootstrap function at the start of `main`. Velopack runs
//! `salve.exe` for installation events and may exit or restart the process.
//!
//! ```ignore
//! let updates = salve_update::bootstrap();
//! // Poll every 50 ms from the splash screen until Done.
//! match updates.startup_step() {
//!     StartupStep::Checking | StartupStep::Downloading { .. } => { /* show progress */ }
//!     StartupStep::Restarting => updates.restart_and_apply(),
//!     StartupStep::Done => { /* open the main window */ }
//! }
//! // Later, Platform::updater() returns Some(Rc::new(updates.clone())).
//! ```
//!
//! The build reads the feed URL and public key from `SALVE_UPDATE_URL` and
//! `SALVE_UPDATE_PUBKEY`. The updater is disabled in development builds and
//! outside a Velopack installation. Once startup is complete, only
//! [`restart_and_apply`](salve_api::Updater::restart_and_apply) restarts the app.

pub mod feed;

#[cfg(windows)]
mod instance;
#[cfg(windows)]
mod package;
#[cfg(windows)]
mod source;
#[cfg(windows)]
mod startup;
#[cfg(windows)]
mod updates;

#[cfg(windows)]
pub use startup::{StartupStep, Timing};
#[cfg(windows)]
pub use updates::{Updates, bootstrap, bootstrap_with, bootstrap_with_cleanup};
