use crate::{
    feed::parse_base_url,
    instance, package,
    source::SignedHttpSource,
    startup::{StartupStep, Timing, decide},
};
use salve_api::{Failure, FailureKind, UpdateState, Updater};
use std::{
    io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, RecvTimeoutError},
    },
    thread,
    time::Instant,
};
use velopack::{Error, UpdateCheck, UpdateManager, VelopackApp, VelopackAsset};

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
    manager: UpdateManager,
    wake: mpsc::Sender<()>,
    root: PathBuf,
    /// Last version a previous process tried to apply.
    attempted: Option<Arc<str>>,
    /// False if another window was already open.
    alone: bool,
}

struct Status {
    state: UpdateState,
    /// Downloaded, verified package awaiting installation.
    ready: Option<VelopackAsset>,
}

struct Splash {
    started: Instant,
    progressed: Instant,
    /// Bytes received and progress percentage during the download.
    seen: (u64, Option<u8>),
    done: bool,
}

/// Call at the start of `main` to handle installation events and start checking for updates.
///
/// Install a `log` logger first to capture Velopack messages.
pub fn bootstrap() -> Updates {
    bootstrap_with(Timing::default())
}

/// [`bootstrap`] with custom timeouts.
pub fn bootstrap_with(timing: Timing) -> Updates {
    bootstrap_with_cleanup(timing, || {})
}

/// Run a short local cleanup before Velopack removes this installation.
/// The callback must not start the UI or wait for the network.
pub fn bootstrap_with_cleanup(timing: Timing, cleanup: impl FnOnce()) -> Updates {
    let root = install_root();
    let alone = root.as_deref().is_some_and(instance::register);
    // Installation hooks may exit. Never let a local package alone trigger
    // an update. Reconcile it with the signed release feed on every launch.
    VelopackApp::build()
        .on_before_uninstall_fast_callback(move |_| cleanup())
        .set_auto_apply_on_startup(false)
        .run();

    let now = Instant::now();
    let mut updates = Updates {
        status: Arc::new(Mutex::new(Status { state: UpdateState::Disabled, ready: None })),
        splash: Arc::new(Mutex::new(Splash { started: now, progressed: now, seen: (0, None), done: false })),
        received: Arc::default(),
        engine: None,
        timing,
    };
    if let Some(root) = root {
        updates.start(root, alone);
    }
    updates
}

/// Directory containing `Update.exe` and `current/`. `None` outside an installation.
fn install_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let root = exe.parent()?.parent()?;
    root.join("Update.exe").is_file().then(|| root.to_owned())
}

impl Updates {
    fn start(&mut self, root: PathBuf, alone: bool) {
        let (Some(url), Some(key)) = (URL, PUBLIC_KEY) else {
            log::info!("Updates disabled because the feed or signing key is absent");
            return;
        };
        let base = match parse_base_url(url) {
            Ok(base) => base,
            Err(error) => return self.fail(Failure::new(FailureKind::Unexpected, error.to_string())),
        };
        let source = SignedHttpSource::new(base, key, Arc::clone(&self.received));
        let manager = match UpdateManager::new(source, None, None) {
            Ok(manager) => manager,
            Err(error) => {
                return log::info!(error:? = error; "Updates disabled outside a Velopack installation");
            }
        };
        {
            let mut status = lock(&self.status);
            status.state = UpdateState::Checking;
        }

        let (wake, woken) = mpsc::channel();
        let worker = (manager.clone(), Arc::clone(&self.status), self.timing.period, root.clone());
        let spawned = thread::Builder::new().name("salve-update".to_owned()).spawn(move || {
            let (manager, status, period, root) = worker;
            loop {
                check(&manager, &status, &root);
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
                let attempted = std::fs::read_to_string(root.join(ATTEMPT_FILE)).ok();
                let attempted = attempted.map(|text| text.trim().into());
                self.engine = Some(Engine { manager, wake, root, attempted, alone });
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
        self.engine.as_ref().map(|engine| engine.manager.get_current_version_as_string())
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
        let asset = {
            let status = lock(&self.status);
            match (&status.state, &status.ready) {
                (UpdateState::Ready { .. }, Some(asset)) => asset.clone(),
                _ => return,
            }
        };
        if let Err(error) = package::verify(&engine.root, &asset) {
            lock(&self.status).ready = None;
            self.fail(failure(&error));
            return;
        }
        record_attempt(&engine.root, &asset.Version);
        let args: Vec<String> = std::env::args().skip(1).collect();
        // Return only on failure. Success terminates this process.
        if let Err(error) = engine.manager.apply_updates_and_restart_with_args(&asset, &args) {
            self.fail(failure(&error));
        }
    }
}

fn record_attempt(root: &Path, version: &str) {
    if let Err(error) = std::fs::write(root.join(ATTEMPT_FILE), version) {
        log::warn!(error:? = error; "Could not save update attempt");
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn ready_state(asset: &VelopackAsset) -> UpdateState {
    let notes = asset.NotesMarkdown.trim();
    UpdateState::Ready {
        version: asset.Version.as_str().into(),
        notes: (!notes.is_empty()).then(|| notes.into()),
    }
}

/// Keep previously downloaded updates available after another check fails.
fn settle(status: &Mutex<Status>, otherwise: UpdateState) {
    let mut status = lock(status);
    status.state = status.ready.as_ref().map_or(otherwise, ready_state);
}

/// Check for and download updates. This blocks the updater thread.
fn check(manager: &UpdateManager, status: &Mutex<Status>, root: &Path) {
    {
        let mut status = lock(status);
        if status.ready.is_none() {
            status.state = UpdateState::Checking;
        }
    }
    let info = match manager.check_for_updates() {
        Ok(UpdateCheck::UpdateAvailable(info)) => info,
        Ok(UpdateCheck::NoUpdateAvailable | UpdateCheck::RemoteIsEmpty) => {
            return settle(status, UpdateState::UpToDate);
        }
        Err(error) => {
            log::warn!(error:? = error; "Update check failed");
            return settle(status, UpdateState::Failed(failure(&error)));
        }
    };
    let target = &info.TargetFullRelease;
    let version: Arc<str> = target.Version.as_str().into();
    {
        let mut status = lock(status);
        if status.ready.as_ref().is_some_and(|ready| {
            ready.Version == target.Version
                && ready.FileName == target.FileName
                && ready.SHA256 == target.SHA256
        }) {
            status.state = ready_state(target);
            return;
        }
        status.state = UpdateState::Downloading { version: Arc::clone(&version), percent: 0 };
    }
    if let Err(error) = package::prepare(root, target) {
        return settle(status, UpdateState::Failed(failure(&error)));
    }
    log::info!("Downloading update");

    let (progress, percents) = mpsc::channel::<i16>();
    let result = thread::scope(|scope| {
        scope.spawn(move || {
            for percent in percents {
                let percent = percent.clamp(0, 100) as u8;
                lock(status).state = UpdateState::Downloading { version: Arc::clone(&version), percent };
            }
        });
        manager.download_updates(&info, Some(progress))
    });
    match result {
        Ok(()) => {
            let mut status = lock(status);
            status.state = ready_state(target);
            status.ready = Some(info.TargetFullRelease);
        }
        Err(error) => {
            log::warn!(error:? = error; "Update download failed");
            settle(status, UpdateState::Failed(failure(&error)));
        }
    }
}

fn failure(error: &Error) -> Failure {
    let kind = match error {
        Error::Io(error) => match error.kind() {
            io::ErrorKind::NotConnected => FailureKind::Offline,
            io::ErrorKind::NotFound => FailureKind::NotFound,
            io::ErrorKind::InvalidData => FailureKind::Unexpected,
            _ => FailureKind::Storage,
        },
        _ => FailureKind::Unexpected,
    };
    Failure::new(kind, error.to_string())
}
