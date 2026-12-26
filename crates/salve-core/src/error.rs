//! Tradução dos erros do SDK para [`Failure`].

use matrix_sdk::{
    Error, HttpError,
    ruma::api::error::{ErrorKind, RetryAfter},
};
use salve_api::{Failure, FailureKind};
use std::fmt::Display;

pub(crate) type Result<T, E = Failure> = std::result::Result<T, E>;

pub(crate) fn unexpected(error: impl Display) -> Failure {
    Failure::new(FailureKind::Unexpected, error.to_string())
}

pub(crate) fn storage(error: impl Display) -> Failure {
    Failure::new(FailureKind::Storage, error.to_string())
}

pub(crate) fn not_found(what: impl Display) -> Failure {
    Failure::new(FailureKind::NotFound, what.to_string())
}

pub(crate) fn http(error: HttpError) -> Failure {
    let kind = match error.client_api_error_kind() {
        Some(kind) => api_kind(kind),
        None if matches!(error, HttpError::Reqwest(_)) => FailureKind::Offline,
        None => FailureKind::Unexpected,
    };
    Failure::new(kind, error.to_string())
}

pub(crate) fn sdk(error: Error) -> Failure {
    let kind = match &error {
        Error::Http(inner) => match inner.client_api_error_kind() {
            Some(kind) => api_kind(kind),
            None if matches!(**inner, HttpError::Reqwest(_)) => FailureKind::Offline,
            None => FailureKind::Unexpected,
        },
        Error::AuthenticationRequired => FailureKind::SessionExpired,
        Error::InsufficientData => FailureKind::NotFound,
        _ => error.client_api_error_kind().map_or(FailureKind::Unexpected, api_kind),
    };
    Failure::new(kind, error.to_string())
}

fn api_kind(kind: &ErrorKind) -> FailureKind {
    match kind {
        ErrorKind::Forbidden => FailureKind::PermissionDenied,
        ErrorKind::UnknownToken(_) | ErrorKind::MissingToken => FailureKind::SessionExpired,
        ErrorKind::NotFound => FailureKind::NotFound,
        ErrorKind::UserDeactivated => FailureKind::AccountDisabled,
        ErrorKind::UserInUse => FailureKind::UserNameTaken,
        ErrorKind::InvalidUsername | ErrorKind::Exclusive => FailureKind::InvalidUserName,
        ErrorKind::WeakPassword => FailureKind::WeakPassword,
        ErrorKind::TooLarge => FailureKind::FileTooLarge { limit_bytes: None },
        ErrorKind::LimitExceeded(data) => FailureKind::RateLimited {
            retry_after_secs: match data.retry_after {
                Some(RetryAfter::Delay(delay)) => u32::try_from(delay.as_secs()).ok(),
                _ => None,
            },
        },
        _ => FailureKind::Unexpected,
    }
}
