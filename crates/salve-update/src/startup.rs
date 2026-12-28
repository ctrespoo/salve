//! How long the splash screen waits for an update.

use salve_api::UpdateState;
use std::{sync::Arc, time::Duration};

/// Startup timeouts and periodic update interval.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// Feed response timeout on startup.
    pub check: Duration,
    /// Total startup wait, including downloads.
    pub total: Duration,
    /// Maximum time without a new byte while downloading.
    pub stall: Duration,
    /// Interval between checks while the app is running.
    pub period: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            check: Duration::from_secs(4),
            total: Duration::from_secs(20),
            stall: Duration::from_secs(6),
            period: Duration::from_secs(30 * 60),
        }
    }
}

/// State displayed on the splash screen.
#[derive(Clone, Debug, PartialEq)]
pub enum StartupStep {
    Checking,
    Downloading {
        version: Arc<str>,
        percent: u8,
    },
    /// The update is ready. Call `restart_and_apply`.
    Restarting,
    /// Open the main window. Any outstanding downloads continue in the background.
    Done,
}

/// `idle` measures time since progress. `attempted` records the last attempted version to prevent restart
/// loops after failed installations.
pub(crate) fn decide(
    state: &UpdateState,
    elapsed: Duration,
    idle: Duration,
    attempted: Option<&str>,
    timing: &Timing,
) -> StartupStep {
    match state {
        UpdateState::Checking if elapsed < timing.check => StartupStep::Checking,
        UpdateState::Downloading { version, percent } if elapsed < timing.total && idle < timing.stall => {
            StartupStep::Downloading { version: Arc::clone(version), percent: *percent }
        }
        UpdateState::Ready { version, .. } if elapsed < timing.total && attempted != Some(&**version) => {
            StartupStep::Restarting
        }
        UpdateState::Checking
        | UpdateState::Downloading { .. }
        | UpdateState::Ready { .. }
        | UpdateState::Disabled
        | UpdateState::UpToDate
        | UpdateState::Failed(_) => StartupStep::Done,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(state: &UpdateState, elapsed: u64, idle: u64, attempted: Option<&str>) -> StartupStep {
        let secs = Duration::from_secs;
        decide(state, secs(elapsed), secs(idle), attempted, &Timing::default())
    }

    #[test]
    fn splash_waits_only_within_limits() {
        assert_eq!(at(&UpdateState::Checking, 1, 1, None), StartupStep::Checking);
        assert_eq!(at(&UpdateState::Checking, 5, 5, None), StartupStep::Done);
        let downloading = UpdateState::Downloading { version: "2.0.0".into(), percent: 10 };
        assert!(matches!(at(&downloading, 10, 1, None), StartupStep::Downloading { percent: 10, .. }));
        assert_eq!(at(&downloading, 10, 7, None), StartupStep::Done);
        assert_eq!(at(&downloading, 21, 0, None), StartupStep::Done);
    }

    #[test]
    fn ready_applies_once_per_version() {
        let ready = UpdateState::Ready { version: "2.0.0".into(), notes: None };
        assert_eq!(at(&ready, 2, 0, None), StartupStep::Restarting);
        assert_eq!(at(&ready, 2, 0, Some("1.9.0")), StartupStep::Restarting);
        assert_eq!(at(&ready, 2, 0, Some("2.0.0")), StartupStep::Done);
        assert_eq!(at(&ready, 30, 0, None), StartupStep::Done);
    }
}
