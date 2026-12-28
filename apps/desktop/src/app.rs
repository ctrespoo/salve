//! Wire up updates, single-instance handling, services and the main window.

use crate::{logger, platform::Desktop, system};
use futures_channel::mpsc::{self, UnboundedReceiver};
use futures_util::StreamExt as _;
use gpui_kit::App;
use salve_api::Platform;
use salve_core::{CallSetup, Config, DpapiSecrets, OAuthRedirect, Shutdown};
use salve_ui::SplashState;
use salve_update::{StartupStep, Updates};
use std::{
    cell::Cell,
    hash::{DefaultHasher, Hash as _, Hasher as _},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};
use url::Url;

struct Folders {
    /// Preferences, session, databases and logs.
    home: PathBuf,
    /// May be cleared at startup.
    cache: PathBuf,
    /// Names for the single-instance synchronization objects.
    instance: String,
}

impl Folders {
    /// `SALVE_HOME` gives a second account or test its own data and instance lock.
    fn find() -> Self {
        if let Some(home) = std::env::var_os("SALVE_HOME").map(PathBuf::from) {
            let mut hasher = DefaultHasher::new();
            home.hash(&mut hasher);
            let instance = format!("Salve.{:016x}", hasher.finish());
            return Self { cache: home.join("cache"), home, instance };
        }
        let roaming = std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
        // Keep user data outside %LOCALAPPDATA%\Salve. Uninstalling removes that directory.
        Self {
            home: roaming.join("Salve"),
            cache: std::env::temp_dir().join("Salve"),
            instance: "Salve".into(),
        }
    }
}

/// OAuth registration requires the application's public URL. Embed it at build time.
fn client_uri() -> Option<Url> {
    let site = option_env!("SALVE_PUBLIC_URL").map(str::to_owned).or_else(|| {
        let feed = Url::parse(option_env!("SALVE_UPDATE_URL")?).ok()?;
        Some(feed.origin().ascii_serialization())
    });
    // Use a reserved domain in development builds.
    Url::parse(site.as_deref().unwrap_or("https://salve.invalid/")).ok()
}

fn config(home: &Path, platform: &dyn salve_api::Platform) -> Option<Config> {
    let (engine, events) = salve_calls::Engine::new();
    Some(Config {
        app_name: Arc::from("Salve"),
        client_uri: client_uri()?,
        device_name: Arc::from("Salve (Windows)"),
        data_dir: home.join("dados"),
        secrets: Arc::new(DpapiSecrets::new(home.join("segredos"))),
        redirect: OAuthRedirect::Loopback,
        privacy: platform.chat_privacy(),
        calls: Some(CallSetup { engine: Box::new(engine), events }),
    })
}

/// Track update checks on startup. Automatic restarts happen only before the main window opens.
fn startup_poll(updates: Updates) -> Box<dyn FnMut() -> SplashState> {
    let mut restarting = false;
    Box::new(move || match updates.startup_step() {
        StartupStep::Checking => SplashState::Checking,
        StartupStep::Downloading { percent, .. } => SplashState::Downloading { percent: Some(percent) },
        // Poll once more so the splash screen shows the notice before exit.
        StartupStep::Restarting if !restarting => {
            restarting = true;
            SplashState::Restarting
        }
        StartupStep::Restarting => {
            // Only failure returns here. Continue with the current version.
            salve_api::Updater::restart_and_apply(&updates);
            SplashState::Done
        }
        StartupStep::Done => SplashState::Done,
    })
}

/// After closing the window, give the call time to disconnect and pending sends time to finish. GPUI's
/// `on_app_quit` allows just 200 ms, which may be shorter than a server round trip.
const QUIT_LIMIT: Duration = Duration::from_secs(4);

fn tray_wanted(platform: &dyn Platform) -> bool {
    platform.read_setting("tray").as_deref() == Some("1")
}

/// Windows sign-in passes this so that Salve starts in the tray.
fn background_start() -> bool {
    std::env::args_os().skip(1).any(|arg| arg == "--background")
}

/// Wait for the startup update without the splash screen, which would put a window on screen and take focus.
fn wait_unseen(mut poll: Box<dyn FnMut() -> SplashState>, done: Box<dyn FnOnce(&mut App)>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while poll() != SplashState::Done {
            cx.background_executor().timer(Duration::from_millis(60)).await;
        }
        cx.update(done);
    })
    .detach();
}

fn open(home: &Path, platform: Rc<dyn Platform>, quit: &Cell<Option<Shutdown>>, cx: &mut App) {
    let Some(config) = config(home, &*platform) else {
        log::error!("Invalid SALVE_PUBLIC_URL, rebuild with a public HTTPS address");
        return cx.quit();
    };
    let (connected, shutdown) = salve_core::start_with_shutdown(config);
    quit.set(Some(shutdown));
    let language = salve_i18n::Language::from_setting(platform.read_setting("language").as_deref());
    let enabled = tray_wanted(&*platform);
    let background = background_start();
    salve_ui::open_with_window(platform, connected, cx, move |window| {
        crate::tray::attach(window, language, enabled, background)
    });
    log::info!("Main window opened");
}

/// Launching a second time or clicking a notification raises the existing window.
fn bring_forward(mut activations: UnboundedReceiver<()>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while activations.next().await.is_some() {
            cx.update(|cx| {
                crate::tray::reveal();
                cx.activate(true);
                if let Some(window) = cx.windows().first().copied()
                    && let Err(error) = window.update(cx, |_, window, _| window.activate_window())
                {
                    log::warn!(error:? = error; "Could not raise the main window");
                }
            });
        }
    })
    .detach();
}

pub fn run() {
    let folders = Folders::find();
    // Keep running if logging is unavailable. There is no other diagnostic sink yet.
    let logging = logger::init(&folders.home.join("logs"));
    let updates = salve_update::bootstrap();
    crate::notify::set_identity();
    log::info!("Starting Salve");
    if let Err(error) = logging {
        log::warn!(error:? = error; "Could not open the log file");
    }

    let (activate, activations) = mpsc::unbounded();
    let _instance = match system::single_instance(&folders.instance, activate.clone()) {
        Ok(Some(instance)) => Some(instance),
        Ok(None) => return log::info!("Salve is already open"),
        Err(error) => {
            log::warn!(error:? = error; "Single-instance lock unavailable");
            None
        }
    };

    let shutdown = Rc::new(Cell::new(None::<Shutdown>));
    let quit = Rc::clone(&shutdown);
    gpui_kit::application().with_assets(salve_ui::Assets).run(move |cx| {
        let updater: Rc<dyn salve_api::Updater> = Rc::new(updates.clone());
        let platform: Rc<dyn Platform> =
            Rc::new(Desktop::new(&folders.home, &folders.cache, activate, Some(updater)));
        bring_forward(activations, cx);
        let hidden = background_start() && tray_wanted(&*platform);
        let main_window = Rc::clone(&platform);
        let poll = startup_poll(updates);
        let done = Box::new(move |cx: &mut App| open(&folders.home, main_window, &quit, cx));
        if hidden {
            wait_unseen(poll, done, cx);
        } else {
            salve_ui::open_splash(platform, poll, done, cx);
        }
    });
    if let Some(core) = shutdown.take()
        && !core.wait(QUIT_LIMIT)
    {
        log::warn!("Core shutdown timed out");
    }
}
