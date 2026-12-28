use crate::SecretStore;
use salve_calls::{CallEngine, EngineEvent, EngineEvents};
use std::{path::PathBuf, sync::Arc};
use url::Url;

/// Call engine supplied to the core. Moves to another thread on Windows.
#[cfg(not(target_family = "wasm"))]
pub type CallEngineHandle = Box<dyn CallEngine + Send>;
#[cfg(target_family = "wasm")]
pub type CallEngineHandle = Box<dyn CallEngine>;

pub struct CallSetup {
    pub engine: CallEngineHandle,
    pub events: EngineEvents<EngineEvent>,
}

/// Configuration supplied by each client platform.
pub struct Config {
    /// Name shown by the provider on the authorization screen.
    pub app_name: Arc<str>,
    /// Public application URL required for OAuth registration. Use the current origin on the Web.
    pub client_uri: Url,
    /// Stable device name shown in the account's device list across language changes.
    pub device_name: Arc<str>,
    /// Database folder on Windows or IndexedDB name prefix on the Web.
    pub data_dir: PathBuf,
    /// Storage for the session and local database passphrase.
    pub secrets: Arc<dyn SecretStore>,
    pub redirect: OAuthRedirect,
    /// Apply the saved settings before the first incoming message is processed.
    pub privacy: salve_api::ChatPrivacy,
    /// When `None`, call commands return `CallsUnavailable`.
    pub calls: Option<CallSetup>,
}

#[derive(Clone, Debug)]
pub enum OAuthRedirect {
    /// Receive the authorization response on a temporary HTTP listener at `127.0.0.1` on Windows.
    Loopback,
    /// Same-origin Web page that returns the response through a channel with the [`crate::OAUTH_CHANNEL`] prefix.
    Page(Url),
}
