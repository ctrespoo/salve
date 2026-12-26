use crate::{
    feed::parse_base_url,
    instance,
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

/// Atualizador do aplicativo instalado. Clonar compartilha o mesmo estado.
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
    /// Última versão que uma execução anterior tentou aplicar.
    attempted: Option<Arc<str>>,
    /// Falso quando outra janela já estava aberta.
    alone: bool,
}

struct Status {
    state: UpdateState,
    /// Pacote já baixado e conferido, ainda não aplicado.
    ready: Option<VelopackAsset>,
}

struct Splash {
    started: Instant,
    progressed: Instant,
    /// Bytes recebidos e, durante o download, o percentual.
    seen: (u64, Option<u8>),
    done: bool,
}

/// Primeira chamada da `main`: trata instalação e atualização e começa a verificar.
///
/// Instale o registro de `log` antes, se quiser as mensagens do Velopack.
pub fn bootstrap() -> Updates {
    bootstrap_with(Timing::default())
}

/// [`bootstrap`] com outros prazos.
pub fn bootstrap_with(timing: Timing) -> Updates {
    let root = install_root();
    let alone = root.as_deref().is_some_and(instance::register);
    // Pode encerrar o processo (instalar, desinstalar) ou reiniciar com o pacote já baixado.
    VelopackApp::build().set_auto_apply_on_startup(alone).run();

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

/// Pasta que contém `Update.exe` e `current\`. `None` fora de uma instalação.
fn install_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let root = exe.parent()?.parent()?;
    root.join("Update.exe").is_file().then(|| root.to_owned())
}

impl Updates {
    fn start(&mut self, root: PathBuf, alone: bool) {
        let (Some(url), Some(key)) = (URL, PUBLIC_KEY) else {
            log::info!("sem SALVE_UPDATE_URL/SALVE_UPDATE_PUBKEY na compilação: atualização desligada");
            return;
        };
        let base = match parse_base_url(url) {
            Ok(base) => base,
            Err(error) => return self.fail(Failure::new(FailureKind::Unexpected, error.to_string())),
        };
        let source = SignedHttpSource::new(base, key, Arc::clone(&self.received));
        let manager = match UpdateManager::new(source, None, None) {
            Ok(manager) => manager,
            Err(error) => return log::info!("cópia não instalada: atualização desligada ({error})"),
        };
        {
            let mut status = lock(&self.status);
            status.ready = manager.get_update_pending_restart();
            status.state = UpdateState::Checking;
        }

        let (wake, woken) = mpsc::channel();
        let worker = (manager.clone(), Arc::clone(&self.status), self.timing.period);
        let spawned = thread::Builder::new().name("salve-update".to_owned()).spawn(move || {
            let (manager, status, period) = worker;
            loop {
                check(&manager, &status);
                match woken.recv_timeout(period) {
                    // Pedidos repetidos durante uma verificação valem por um.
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
        log::warn!("atualização: {failure}");
        lock(&self.status).state = UpdateState::Failed(failure);
    }

    /// Versão instalada, quando há instalação.
    pub fn installed_version(&self) -> Option<String> {
        self.engine.as_ref().map(|engine| engine.manager.get_current_version_as_string())
    }

    /// Passo da tela de abertura. Depois de [`StartupStep::Done`], não volta atrás.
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

    /// Encerra a espera da abertura ("pular"). O download continua.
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
            self.fail(Failure::new(FailureKind::Unexpected, "a verificação de atualizações parou"));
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
        record_attempt(&engine.root, &asset.Version);
        let args: Vec<String> = std::env::args().skip(1).collect();
        // Só retorna em caso de erro: o sucesso encerra o processo.
        if let Err(error) = engine.manager.apply_updates_and_restart_with_args(&asset, &args) {
            self.fail(failure(&error));
        }
    }
}

fn record_attempt(root: &Path, version: &str) {
    if let Err(error) = std::fs::write(root.join(ATTEMPT_FILE), version) {
        log::warn!("não foi possível registrar a tentativa de atualização: {error}");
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

/// Uma falha não esconde um pacote que já está pronto.
fn settle(status: &Mutex<Status>, otherwise: UpdateState) {
    let mut status = lock(status);
    status.state = status.ready.as_ref().map_or(otherwise, ready_state);
}

/// Verifica e baixa. Bloqueia; roda na thread do atualizador.
fn check(manager: &UpdateManager, status: &Mutex<Status>) {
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
            log::warn!("verificação de atualização: {error}");
            return settle(status, UpdateState::Failed(failure(&error)));
        }
    };
    let target = &info.TargetFullRelease;
    let version: Arc<str> = target.Version.as_str().into();
    {
        let mut status = lock(status);
        if status.ready.as_ref().is_some_and(|ready| ready.Version == target.Version) {
            status.state = ready_state(target);
            return;
        }
        status.state = UpdateState::Downloading { version: Arc::clone(&version), percent: 0 };
    }
    log::info!("baixando {version} ({} deltas)", info.DeltasToTarget.len());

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
            log::warn!("download da atualização: {error}");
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
