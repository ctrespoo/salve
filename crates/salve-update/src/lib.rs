//! Atualização automática do Salve no Windows (Velopack + feed assinado com minisign).
//!
//! Na `main` do aplicativo, antes de qualquer outra coisa (o instalador e o atualizador executam o
//! próprio `salve.exe` e o processo pode terminar ou reiniciar ali):
//!
//! ```ignore
//! let updates = salve_update::bootstrap();
//! // Tela de abertura: chame em um temporizador de ~50 ms até sair `Done`.
//! match updates.startup_step() {
//!     StartupStep::Checking | StartupStep::Downloading { .. } => { /* mostrar progresso */ }
//!     StartupStep::Restarting => updates.restart_and_apply(), // não retorna se der certo
//!     StartupStep::Done => { /* abrir a janela principal */ }
//! }
//! // Depois, `Platform::updater()` devolve `Some(Rc::new(updates.clone()))`.
//! ```
//!
//! O endereço do feed e a chave pública vêm de `SALVE_UPDATE_URL` e `SALVE_UPDATE_PUBKEY` na
//! compilação. Sem eles, ou fora de uma instalação (`cargo run`), o estado é `Disabled`.
//! O aplicativo nunca reinicia sozinho depois da abertura: só com
//! [`restart_and_apply`](salve_api::Updater::restart_and_apply).

pub mod feed;

#[cfg(windows)]
mod instance;
#[cfg(windows)]
mod source;
#[cfg(windows)]
mod startup;
#[cfg(windows)]
mod updates;

#[cfg(windows)]
pub use startup::{StartupStep, Timing};
#[cfg(windows)]
pub use updates::{Updates, bootstrap, bootstrap_with};
