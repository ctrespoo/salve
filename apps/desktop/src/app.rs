//! Montagem do aplicativo: atualização, instância única, serviços e janela.

use crate::{logger, platform::Desktop, system};
use futures_channel::mpsc::{self, UnboundedReceiver};
use futures_util::StreamExt as _;
use gpui_kit::App;
use salve_api::Platform;
use salve_core::{CallSetup, Config, DefaultChannels, DpapiSecrets, OAuthRedirect, Shutdown};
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
    /// Preferências, sessão, bancos e logs.
    home: PathBuf,
    /// Apagável a cada abertura.
    cache: PathBuf,
    /// Nome dos objetos que garantem uma instância só.
    instance: String,
}

impl Folders {
    /// `SALVE_HOME` isola uma segunda conta ou um teste, com instância própria.
    fn find() -> Self {
        if let Some(home) = std::env::var_os("SALVE_HOME").map(PathBuf::from) {
            let mut hasher = DefaultHasher::new();
            home.hash(&mut hasher);
            let instance = format!("Salve.{:016x}", hasher.finish());
            return Self { cache: home.join("cache"), home, instance };
        }
        let roaming = std::env::var_os("APPDATA").map_or_else(std::env::temp_dir, PathBuf::from);
        // Fora de %LOCALAPPDATA%\Salve, que é a pasta de instalação e some na desinstalação.
        Self {
            home: roaming.join("Salve"),
            cache: std::env::temp_dir().join("Salve"),
            instance: "Salve".into(),
        }
    }
}

/// Página pública exigida no registro OAuth: a do próprio site, gravada na compilação.
fn client_uri() -> Option<Url> {
    let site = option_env!("SALVE_PUBLIC_URL").map(str::to_owned).or_else(|| {
        let feed = Url::parse(option_env!("SALVE_UPDATE_URL")?).ok()?;
        Some(feed.origin().ascii_serialization())
    });
    // Compilação de desenvolvimento: um domínio reservado, que nunca existe.
    Url::parse(site.as_deref().unwrap_or("https://salve.invalid/")).ok()
}

fn config(home: &Path, language: Option<&str>) -> Option<Config> {
    let default_channels = if language == Some("en") {
        DefaultChannels {
            general: "general".into(),
            announcements: "announcements".into(),
            voice: "Voice room".into(),
        }
    } else {
        DefaultChannels::default()
    };
    let (engine, events) = salve_calls::Engine::new();
    Some(Config {
        app_name: Arc::from("Salve"),
        client_uri: client_uri()?,
        device_name: Arc::from("Salve (Windows)"),
        data_dir: home.join("dados"),
        secrets: Arc::new(DpapiSecrets::new(home.join("segredos"))),
        redirect: OAuthRedirect::Loopback,
        default_channels,
        calls: Some(CallSetup { engine: Box::new(engine), events }),
    })
}

/// Acompanha a verificação de abertura. Só reinicia aqui, antes de existir a janela principal.
fn startup_poll(updates: Updates) -> Box<dyn FnMut() -> SplashState> {
    let mut restarting = false;
    Box::new(move || match updates.startup_step() {
        StartupStep::Checking => SplashState::Checking,
        StartupStep::Downloading { percent, .. } => SplashState::Downloading { percent: Some(percent) },
        // Uma consulta a mais, para a tela mostrar o aviso antes de o processo sair.
        StartupStep::Restarting if !restarting => {
            restarting = true;
            SplashState::Restarting
        }
        StartupStep::Restarting => {
            // Só retorna se não der certo; então o Salve abre na versão atual.
            salve_api::Updater::restart_and_apply(&updates);
            SplashState::Done
        }
        StartupStep::Done => SplashState::Done,
    })
}

/// Quanto o processo espera, já sem janela, pela saída da chamada e pelos envios em andamento.
/// O `on_app_quit` do GPUI dá 200 ms, pouco para uma ida ao provedor.
const QUIT_LIMIT: Duration = Duration::from_secs(4);

fn open(home: &Path, platform: Rc<dyn Platform>, quit: &Cell<Option<Shutdown>>, cx: &mut App) {
    let Some(config) = config(home, platform.read_setting("language").as_deref()) else {
        log::error!("endereço público inválido em SALVE_PUBLIC_URL: compile novamente");
        return cx.quit();
    };
    let (connected, shutdown) = salve_core::start_with_shutdown(config);
    quit.set(Some(shutdown));
    salve_ui::open(platform, connected, cx);
    log::info!("janela principal aberta");
}

/// Segunda abertura e clique em aviso trazem a janela à frente.
fn bring_forward(mut activations: UnboundedReceiver<()>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while activations.next().await.is_some() {
            cx.update(|cx| {
                cx.activate(true);
                if let Some(window) = cx.windows().first().copied()
                    && let Err(error) = window.update(cx, |_, window, _| window.activate_window())
                {
                    log::warn!("não foi possível trazer a janela à frente: {error}");
                }
            });
        }
    })
    .detach();
}

pub fn run() {
    let folders = Folders::find();
    // Sem log o aplicativo ainda funciona; não há outro lugar para avisar.
    let logging = logger::init(&folders.home.join("logs"));
    // Primeiro: o instalador e o atualizador executam este mesmo programa e podem encerrá-lo.
    let updates = salve_update::bootstrap();
    log::info!("Salve {} iniciando", env!("CARGO_PKG_VERSION"));
    if let Err(error) = logging {
        log::warn!("sem arquivo de log: {error}");
    }

    let (activate, activations) = mpsc::unbounded();
    let _instance = match system::single_instance(&folders.instance, activate.clone()) {
        Ok(Some(instance)) => Some(instance),
        Ok(None) => return log::info!("o Salve já está aberto"),
        Err(error) => {
            log::warn!("sem garantia de instância única: {error}");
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
        let main_window = Rc::clone(&platform);
        salve_ui::open_splash(
            platform,
            startup_poll(updates),
            Box::new(move |cx| open(&folders.home, main_window, &quit, cx)),
            cx,
        );
    });
    if let Some(core) = shutdown.take()
        && !core.wait(QUIT_LIMIT)
    {
        log::warn!("o núcleo não terminou a tempo ao fechar");
    }
}
