//! Map SDK errors to [`Failure`].

use matrix_sdk::{
    Error, HttpError,
    ruma::api::error::{ErrorKind, FromHttpResponseError, RetryAfter},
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
    Failure::new(http_kind(&error), error.to_string())
}

pub(crate) fn sdk(error: Error) -> Failure {
    Failure::new(kind(&error), error.to_string())
}

pub(crate) fn kind(error: &Error) -> FailureKind {
    match error {
        Error::Http(inner) => http_kind(inner),
        Error::AuthenticationRequired => FailureKind::SessionExpired,
        Error::InsufficientData => FailureKind::NotFound,
        _ => error.client_api_error_kind().map_or(FailureKind::Unexpected, api_kind),
    }
}

/// Treat a 5xx or malformed response as a provider error. Connectivity may still be working.
pub(crate) fn http_kind(error: &HttpError) -> FailureKind {
    if let HttpError::Cached(inner) = error {
        return http_kind(inner);
    }
    if let Some(response) = error.as_client_api_error() {
        return if response.status_code.is_server_error() {
            FailureKind::ServerUnavailable
        } else {
            response.error_kind().map_or(FailureKind::Unexpected, api_kind)
        };
    }
    match error {
        HttpError::Reqwest(inner) if inner.is_decode() => FailureKind::ServerUnavailable,
        HttpError::Reqwest(_) => FailureKind::Offline,
        HttpError::Api(inner) if matches!(**inner, FromHttpResponseError::Deserialization(_)) => {
            FailureKind::ServerUnavailable
        }
        _ => error.client_api_error_kind().map_or(FailureKind::Unexpected, api_kind),
    }
}

fn retry_seconds(delay: std::time::Duration) -> Option<u32> {
    // Display whole seconds without suggesting a retry before the server's deadline.
    u32::try_from(delay.as_nanos().div_ceil(1_000_000_000).max(1)).ok()
}

fn api_kind(kind: &ErrorKind) -> FailureKind {
    match kind {
        ErrorKind::Forbidden => FailureKind::PermissionDenied,
        ErrorKind::UnknownToken(_) | ErrorKind::MissingToken => FailureKind::SessionExpired,
        ErrorKind::NotFound => FailureKind::NotFound,
        ErrorKind::UserDeactivated => FailureKind::AccountDisabled,
        ErrorKind::RoomInUse => FailureKind::AliasTaken,
        ErrorKind::UserInUse => FailureKind::UserNameTaken,
        ErrorKind::InvalidUsername | ErrorKind::Exclusive => FailureKind::InvalidUserName,
        ErrorKind::WeakPassword => FailureKind::WeakPassword,
        ErrorKind::TooLarge => FailureKind::FileTooLarge { limit_bytes: None },
        ErrorKind::LimitExceeded(data) => FailureKind::RateLimited {
            retry_after_secs: match data.retry_after {
                Some(RetryAfter::Delay(delay)) => retry_seconds(delay),
                _ => None,
            },
        },
        _ => FailureKind::Unexpected,
    }
}

#[cfg(test)]
mod tests {
    use super::{http_kind, retry_seconds};
    use matrix_sdk::{HttpError, ruma::api::error::FromHttpResponseError};
    use salve_api::FailureKind;
    use std::{sync::Arc, time::Duration};

    #[test]
    fn cached_errors_keep_the_kind_of_their_cause() {
        let malformed = serde_json::from_str::<()>("x").unwrap_err();
        let cause = FromHttpResponseError::Deserialization(malformed.into());
        let cached = HttpError::Cached(Arc::new(HttpError::Api(Box::new(cause))));
        assert_eq!(http_kind(&cached), FailureKind::ServerUnavailable);
    }

    #[test]
    fn retry_after_never_rounds_down() {
        for (ms, seconds) in [(0, 1), (1, 1), (850, 1), (1000, 1), (1001, 2), (2400, 3)] {
            assert_eq!(retry_seconds(Duration::from_millis(ms)), Some(seconds));
        }
        assert_eq!(retry_seconds(Duration::MAX), None);
    }
}
