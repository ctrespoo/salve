use crate::SecretStore;
use salve_calls::{CallEngine, EngineEvent, EngineEvents};
use std::{path::PathBuf, sync::Arc};
use url::Url;

/// Motor de chamadas entregue ao núcleo. No Windows ele muda de thread.
#[cfg(not(target_family = "wasm"))]
pub type CallEngineHandle = Box<dyn CallEngine + Send>;
#[cfg(target_family = "wasm")]
pub type CallEngineHandle = Box<dyn CallEngine>;

pub struct CallSetup {
    pub engine: CallEngineHandle,
    pub events: EngineEvents<EngineEvent>,
}

/// O que a casca (Windows, Web, móvel) informa ao núcleo.
pub struct Config {
    /// Nome mostrado pelo provedor na tela de autorização.
    pub app_name: Arc<str>,
    /// Página pública do aplicativo, exigida no registro OAuth. Na Web, a própria origem.
    pub client_uri: Url,
    /// Nome deste aparelho na lista de aparelhos da conta. Não é traduzido.
    pub device_name: Arc<str>,
    /// Windows: pasta dos bancos locais. Web: prefixo do nome dos bancos IndexedDB.
    pub data_dir: PathBuf,
    /// Onde ficam a sessão e a senha do banco local.
    pub secrets: Arc<dyn SecretStore>,
    pub redirect: OAuthRedirect,
    /// Nomes dos canais criados junto com uma comunidade.
    pub default_channels: DefaultChannels,
    /// `None`: todo pedido de chamada responde `CallsUnavailable`.
    pub calls: Option<CallSetup>,
}

#[derive(Clone, Debug)]
pub enum OAuthRedirect {
    /// O núcleo abre um servidor HTTP em `127.0.0.1` e recebe a resposta nele (Windows).
    Loopback,
    /// Página da própria origem que publica `location.href` no canal [`crate::OAUTH_CHANNEL`] (Web).
    Page(Url),
}

#[derive(Clone, Debug)]
pub struct DefaultChannels {
    pub general: Arc<str>,
    pub announcements: Arc<str>,
    pub voice: Arc<str>,
}

impl Default for DefaultChannels {
    fn default() -> Self {
        Self { general: "geral".into(), announcements: "avisos".into(), voice: "Sala de voz".into() }
    }
}
