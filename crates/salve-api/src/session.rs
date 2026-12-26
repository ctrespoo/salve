use crate::{DeviceId, Failure, MediaId, UserId, VerificationId};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum SessionState {
    /// Abrindo a sessão salva neste aparelho.
    Restoring,
    SignedOut {
        reason: Option<Failure>,
    },
    SigningIn,
    /// O login continua no navegador. `url` permite reabrir a página.
    WaitingBrowser {
        url: Arc<str>,
    },
    SignedIn(Account),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub user_id: UserId,
    pub device_id: DeviceId,
    pub display_name: Arc<str>,
    pub avatar: Option<MediaId>,
    /// Página do provedor para gerenciar senha e conta, quando existe.
    pub manage_url: Option<Arc<str>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Provider {
    pub server: Arc<str>,
    pub password: bool,
    pub browser: bool,
    pub registration: Registration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Registration {
    Unavailable,
    /// O cadastro acontece na página do provedor.
    Browser,
    /// O cadastro pode ser feito no próprio Salve.
    Form {
        needs_token: bool,
    },
    /// O provedor exige etapas (e-mail, captcha) que só a página dele oferece.
    ExternalPage {
        url: Arc<str>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connection {
    Connecting,
    /// Primeira sincronização da conta neste aparelho.
    Syncing,
    Online,
    Offline,
}

/// Estado da proteção desta conta neste aparelho.
#[derive(Clone, Debug, PartialEq)]
pub struct Security {
    pub this_device_verified: bool,
    pub recovery: RecoveryState,
    pub devices: Arc<[Device]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoveryState {
    Unknown,
    Disabled,
    Enabled,
    /// Há backup no servidor, mas este aparelho ainda não tem a chave.
    Incomplete,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: DeviceId,
    pub name: Arc<str>,
    pub verified: bool,
    pub current: bool,
    pub last_seen_ms: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Verification {
    pub id: VerificationId,
    pub user: UserId,
    pub device_name: Option<Arc<str>>,
    /// Verificação entre aparelhos da mesma conta.
    pub own_device: bool,
    pub step: VerificationStep,
}

#[derive(Clone, Debug, PartialEq)]
pub enum VerificationStep {
    /// Outra pessoa ou aparelho pediu a verificação.
    Requested,
    WaitingOther,
    /// Comparar na ordem recebida.
    Compare(VerificationCode),
    Confirming,
    Done,
    Cancelled(Failure),
}

#[derive(Clone, Debug, PartialEq)]
pub enum VerificationCode {
    /// Símbolo e nome do símbolo em inglês, conforme a especificação Matrix.
    Emoji(Arc<[(Arc<str>, Arc<str>)]>),
    Numbers([u16; 3]),
}
