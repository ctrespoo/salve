use crate::{
    feed::{Release, parse_base_url},
    instance, package,
    source::{Source, UpdateError},
    startup::{StartupStep, Timing, decide},
};
use salve_api::{Failure, FailureKind, UpdateState, Updater};
use salve_package::{HELPER, Installation, UpdateRequest};
use std::{
    ffi::OsString,
    path::Path,
    process::Command,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Instant,
};

const URL: Option<&str> = option_env!("SALVE_UPDATE_URL");
const PUBLIC_KEY: Option<&str> = option_env!("SALVE_UPDATE_PUBKEY");
const ATTEMPT_FILE: &str = "salve-update.attempt";

/// Updater for the installed app. Clones share state.
#[derive(Clone)]
pub struct Updates {
    status: Arc<Mutex<Status>>,
    splash: Arc<Mutex<Splash>>,
    received: Arc<AtomicU64>,
    engine: Option<Engine>,
    timing: Timing,
}

#[derive(Clone)]
struct Engine {
    installation: Installation,
    wake: mpsc::Sender<()>,
    /// Last version a previous process tried to apply.
    attempted: Option<Arc<str>>,
    /// False if another window was already open.
    alone: bool,
}

struct Status {
    state: UpdateState,
    /// Downloaded, verified package awaiting installation.
    ready: Option<Release>,
}

struct Splash {
    started: Instant,
    progressed: Instant,
    /// Bytes received and progress percentage during the download.
    seen: (u64, Option<u8>),
    done: bool,
}

/// Call at the start of `main` to start checking for updates.
///
/// Install a `log` logger first to capture messages.
pub fn bootstrap() -> Updates {
    bootstrap_with(Timing::default())
}

/// [`bootstrap`] with custom timeouts.
pub fn bootstrap_with(timing: Timing) -> Updates {
    let installation = std::env::current_exe().ok().and_then(|exe| Installation::containing(&exe));
    let alone = installation.as_ref().is_some_and(|installation| instance::register(&installation.root));
    let now = Instant::now();
    let mut updates = Updates {
        status: Arc::new(Mutex::new(Status { state: UpdateState::Disabled, ready: None })),
        splash: Arc::new(Mutex::new(Splash { started: now, progressed: now, seen: (0, None), done: false })),
        received: Arc::default(),
        engine: None,
        timing,
    };
    if let Some(installation) = installation {
        updates.start(installation, alone);
    }
    updates
}

impl Updates {
    fn start(&mut self, installation: Installation, alone: bool) {
        let (Some(url), Some(key)) = (URL, PUBLIC_KEY) else {
            log::info!("Updates disabled because the feed or signing key is absent");
            return;
        };
        let base = match parse_base_url(url) {
            Ok(base) => base,
            Err(error) => return self.fail(Failure::new(FailureKind::Unexpected, error.to_string())),
        };
        let source = Source::new(base, key, installation.info.id.clone());
        lock(&self.status).state = UpdateState::Checking;

        let (wake, woken) = mpsc::channel();
        let worker =
            (installation.clone(), Arc::clone(&self.status), Arc::clone(&self.received), self.timing.period);
        let spawned = thread::Builder::new().name("salve-update".to_owned()).spawn(move || {
            let (installation, status, received, period) = worker;
            loop {
                check(&source, &installation, &status, &received);
                match woken.recv_timeout(period) {
                    // Coalesce repeated requests while a check is running.
                    Ok(()) => while woken.try_recv().is_ok() {},
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        match spawned {
            Ok(_) => {
                let attempted = std::fs::read_to_string(installation.root.join(ATTEMPT_FILE)).ok();
                let attempted = attempted.map(|text| text.trim().into());
                self.engine = Some(Engine { installation, wake, attempted, alone });
            }
            Err(error) => self.fail(Failure::new(FailureKind::Unexpected, error.to_string())),
        }
    }

    fn fail(&self, failure: Failure) {
        log::warn!(error:? = failure; "Update failed");
        lock(&self.status).state = UpdateState::Failed(failure);
    }

    /// Installed version, if any.
    pub fn installed_version(&self) -> Option<String> {
        self.engine.as_ref().map(|engine| engine.installation.info.version.to_string())
    }

    /// Advance startup. Once [`StartupStep::Done`] is reached, remain there.
    pub fn startup_step(&self) -> StartupStep {
        let Some(engine) = self.engine.as_ref().filter(|engine| engine.alone) else {
            return StartupStep::Done;
        };
        let mut splash = lock(&self.splash);
        if splash.done {
            return StartupStep::Done;
        }
        let state = self.state();
        let percent = match &state {
            UpdateState::Downloading { percent, .. } => Some(*percent),
            UpdateState::Disabled
            | UpdateState::UpToDate
            | UpdateState::Checking
            | UpdateState::Ready { .. }
            | UpdateState::Failed(_) => None,
        };
        let seen = (self.received.load(Ordering::Relaxed), percent);
        if seen != splash.seen {
            splash.seen = seen;
            splash.progressed = Instant::now();
        }
        let step = decide(
            &state,
            splash.started.elapsed(),
            splash.progressed.elapsed(),
            engine.attempted.as_deref(),
            &self.timing,
        );
        splash.done = step == StartupStep::Done;
        step
    }

    /// Skip the startup wait. Downloads continue.
    pub fn skip_startup(&self) {
        lock(&self.splash).done = true;
    }
}

impl Updater for Updates {
    fn state(&self) -> UpdateState {
        lock(&self.status).state.clone()
    }

    fn check(&self) {
        if let Some(engine) = &self.engine
            && engine.wake.send(()).is_err()
        {
            self.fail(Failure::new(FailureKind::Unexpected, "update check stopped"));
        }
    }

    fn restart_and_apply(&self) {
        let Some(engine) = &self.engine else { return };
        let release = {
            let status = lock(&self.status);
            match (&status.state, &status.ready) {
                (UpdateState::Ready { .. }, Some(release)) => release.clone(),
                _ => return,
            }
        };
        let root = &engine.installation.root;
        let startup = engine.alone && !lock(&self.splash).done;
        let started = package::path(root, &release).and_then(|package| {
            package::verify(&package, &release)?;
            record_attempt(root, &release.version.to_string());
            let request = UpdateRequest {
                package,
                sha256: release.sha256,
                process: std::process::id(),
                args: relaunch_args(std::env::args_os().skip(1), startup),
            };
            Ok(Command::new(root.join(HELPER)).args(request.into_args()).current_dir(root).spawn()?)
        });
        match started {
            // The helper waits for this process, replaces its files and opens it again.
            Ok(_) => std::process::exit(0),
            Err(error) => {
                lock(&self.status).ready = None;
                self.fail(failure(&error));
                // The window opens with the current version, so a later restart is not part of startup.
                self.skip_startup();
            }
        }
    }
}

/// A restart requested from the open window must bring it back, even if this launch went to the tray.
/// The automatic restart during startup repeats the launch as it was.
fn relaunch_args(args: impl Iterator<Item = OsString>, startup: bool) -> Vec<OsString> {
    args.filter(|arg| startup || arg != "--background").collect()
}

fn record_attempt(root: &Path, version: &str) {
    if let Err(error) = std::fs::write(root.join(ATTEMPT_FILE), version) {
        log::warn!(error:? = error; "Could not save update attempt");
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ready_state(release: &Release) -> UpdateState {
    let notes = release.notes.trim();
    UpdateState::Ready {
        version: release.version.to_string().into(),
        notes: (!notes.is_empty()).then(|| notes.into()),
    }
}

/// Keep previously downloaded updates available after another check fails.
fn settle(status: &Mutex<Status>, otherwise: UpdateState) {
    let mut status = lock(status);
    status.state = status.ready.as_ref().map_or(otherwise, ready_state);
}

/// Check for and download updates. This blocks the updater thread.
fn check(source: &Source, installation: &Installation, status: &Mutex<Status>, received: &AtomicU64) {
    {
        let mut status = lock(status);
        if status.ready.is_none() {
            status.state = UpdateState::Checking;
        }
    }
    let release = match source.latest() {
        Ok(release) if release.version > installation.info.version => release,
        Ok(_) => return settle(status, UpdateState::UpToDate),
        Err(error) => {
            log::warn!(error:? = error; "Update check failed");
            return settle(status, UpdateState::Failed(failure(&error)));
        }
    };
    let version: Arc<str> = release.version.to_string().into();
    let downloading = |percent| UpdateState::Downloading { version: Arc::clone(&version), percent };
    {
        let mut status = lock(status);
        if status.ready.as_ref() == Some(&release) {
            status.state = ready_state(&release);
            return;
        }
        status.state = downloading(0);
    }

    let mut last = 0;
    let result = package::obtain(&installation.root, &release, |file| {
        log::info!("Downloading update");
        source.download(&release, file, |done| {
            received.store(done, Ordering::Relaxed);
            let percent = (done * 100 / release.size).min(100) as u8;
            if percent != last {
                last = percent;
                lock(status).state = downloading(percent);
            }
        })
    });
    let mut current = lock(status);
    match result {
        Ok(()) => {
            current.state = ready_state(&release);
            current.ready = Some(release);
        }
        Err(error) => {
            log::warn!(error:? = error; "Update download failed");
            // Downloading a newer version discards the package that was ready before.
            current.ready = None;
            current.state = UpdateState::Failed(failure(&error));
        }
    }
}

fn failure(error: &UpdateError) -> Failure {
    let kind = match error {
        UpdateError::Offline(_) => FailureKind::Offline,
        UpdateError::NotFound(_) => FailureKind::NotFound,
        UpdateError::Rejected(_) => FailureKind::Unexpected,
        UpdateError::Storage(_) => FailureKind::Storage,
    };
    Failure::new(kind, error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_requested_restart_reopens_the_window() {
        let args = || ["--background", "--other"].map(OsString::from).into_iter();
        assert_eq!(relaunch_args(args(), true), args().collect::<Vec<_>>());
        assert_eq!(relaunch_args(args(), false), [OsString::from("--other")]);
    }
}
