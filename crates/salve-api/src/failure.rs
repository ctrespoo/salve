use std::sync::Arc;
use thiserror::Error;

/// Motivo de falha que a interface traduz. `detail` é técnico e serve ao diagnóstico.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
#[error("{kind:?}: {detail}")]
pub struct Failure {
    pub kind: FailureKind,
    pub detail: Arc<str>,
}

impl Failure {
    pub fn new(kind: FailureKind, detail: impl Into<Arc<str>>) -> Self {
        Self { kind, detail: detail.into() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FailureKind {
    Offline,
    ProviderNotFound,
    /// O provedor não oferece o que o Salve precisa (por exemplo, sincronização moderna).
    ProviderUnsupported,
    WrongCredentials,
    AccountDisabled,
    UserNameTaken,
    InvalidUserName,
    WeakPassword,
    RegistrationClosed,
    RegistrationTokenInvalid,
    SessionExpired,
    Cancelled,
    RateLimited {
        retry_after_secs: Option<u32>,
    },
    PermissionDenied,
    NotFound,
    FileTooLarge {
        limit_bytes: Option<u64>,
    },
    WrongRecoveryKey,
    VerificationMismatch,
    /// O provedor da conta não informa um serviço de chamadas.
    CallsUnavailable,
    /// A pessoa ou o sistema negou o microfone.
    MicrophoneDenied,
    CameraDenied,
    CaptureDenied,
    DeviceNotFound,
    /// A janela transmitida foi fechada.
    ShareSourceClosed,
    /// A conexão caiu e a transmissão não pôde voltar.
    ShareLost,
    ConnectionLost,
    /// O provedor respondeu com erro. A internet está bem.
    ServerUnavailable,
    /// Este aparelho entrou na chamada em outra janela.
    OpenedElsewhere,
    Storage,
    Unexpected,
}
