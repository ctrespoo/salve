//! Arranque por plataforma: thread própria no Windows, `spawn_local` na Web.

use crate::{Config, actor};
use futures_channel::mpsc::{self, UnboundedSender};
use salve_api::{Backend, Command, Connected, Event, Frame, Rect, RequestId, TrackId, VideoMethod};
use salve_api::{Failure, FailureKind, VideoOutput};
use std::rc::Rc;

/// Canal `BroadcastChannel` em que a página de retorno OAuth publica `location.href`.
pub const OAUTH_CHANNEL: &str = "salve-oauth";

/// `detail` da falha [`FailureKind::Storage`] quando outra aba já está usando a conta.
pub const TAB_LOCKED: &str = "another-tab";

struct Handle {
    commands: UnboundedSender<(RequestId, Command)>,
    events: UnboundedSender<Event>,
    video: Rc<dyn VideoOutput>,
}

impl Backend for Handle {
    fn send(&self, request: RequestId, command: Command) {
        if self.commands.unbounded_send((request, command)).is_err() {
            let failure = Failure::new(FailureKind::Unexpected, "o núcleo encerrou");
            // Sem leitor de eventos não há quem avisar.
            let _ = self.events.unbounded_send(Event::Finished { request, result: Err(failure) });
        }
    }

    fn video(&self) -> Rc<dyn VideoOutput> {
        Rc::clone(&self.video)
    }
}

struct NoVideo;

impl VideoOutput for NoVideo {
    fn method(&self) -> VideoMethod {
        VideoMethod::Frames
    }

    fn latest_frame(&self, _track: &TrackId) -> Option<Frame> {
        None
    }

    fn size(&self, _track: &TrackId) -> Option<(u32, u32)> {
        None
    }

    fn place(
        &self,
        _track: &TrackId,
        _area: Option<Rect>,
        _clip: Rect,
        _corner_radius: f32,
        _covers: &[Rect],
    ) {
    }
}

/// Inicia os serviços. Chame na thread da interface.
///
/// A sessão salva neste aparelho é reaberta sozinha; acompanhe [`Event::Session`].
pub fn start(config: Config) -> Connected {
    launch_core(config).0
}

/// Como [`start`], mais o encerramento ordenado que a casca usa ao fechar o aplicativo.
#[cfg(not(target_family = "wasm"))]
pub fn start_with_shutdown(config: Config) -> (Connected, Shutdown) {
    let (connected, quit) = launch_core(config);
    (connected, Shutdown { quit })
}

/// Pedido de encerramento do núcleo.
#[cfg(not(target_family = "wasm"))]
pub struct Shutdown {
    quit: UnboundedSender<actor::Quit>,
}

#[cfg(not(target_family = "wasm"))]
impl Shutdown {
    /// Sai da chamada, entrega os envios à fila persistente e para a sincronização, mantendo a
    /// conta. Bloqueia até terminar ou até `limit`; devolve `false` se o tempo acabou.
    pub fn wait(self, limit: std::time::Duration) -> bool {
        let (done, finished) = std::sync::mpsc::channel();
        if self.quit.unbounded_send(done).is_err() {
            return true;
        }
        !matches!(finished.recv_timeout(limit), Err(std::sync::mpsc::RecvTimeoutError::Timeout))
    }
}

fn launch_core(config: Config) -> (Connected, UnboundedSender<actor::Quit>) {
    let video = match &config.calls {
        Some(setup) => setup.engine.video(),
        None => Rc::new(NoVideo),
    };
    let (commands, command_queue) = mpsc::unbounded();
    let (events, event_queue) = mpsc::unbounded();
    let (quit, quit_queue) = mpsc::unbounded();
    launch(config, command_queue, events.clone(), quit_queue);
    (Connected { backend: Rc::new(Handle { commands, events, video }), events: event_queue }, quit)
}

#[cfg(not(target_family = "wasm"))]
fn launch(
    config: Config,
    commands: mpsc::UnboundedReceiver<(RequestId, Command)>,
    events: UnboundedSender<Event>,
    quit: mpsc::UnboundedReceiver<actor::Quit>,
) {
    // Os futuros do SDK são grandes: a pilha padrão de 1 MiB do Windows estoura.
    const STACK: usize = 8 << 20;
    let report = events.clone();
    let thread = std::thread::Builder::new().name("salve-core".into()).stack_size(STACK);
    let spawned = thread.spawn(move || {
        let runtime =
            tokio::runtime::Builder::new_multi_thread().enable_all().thread_stack_size(STACK).build();
        match runtime {
            Ok(runtime) => runtime.block_on(actor::run(config, commands, events, quit)),
            Err(error) => report_fatal(&events, error.to_string()),
        }
    });
    if let Err(error) = spawned {
        report_fatal(&report, error.to_string());
    }
}

#[cfg(not(target_family = "wasm"))]
fn report_fatal(events: &UnboundedSender<Event>, detail: String) {
    let reason = Some(Failure::new(FailureKind::Unexpected, detail));
    let _ = events.unbounded_send(Event::Session(salve_api::SessionState::SignedOut { reason }));
}

#[cfg(target_family = "wasm")]
fn launch(
    config: Config,
    commands: mpsc::UnboundedReceiver<(RequestId, Command)>,
    events: UnboundedSender<Event>,
    quit: mpsc::UnboundedReceiver<actor::Quit>,
) {
    wasm_bindgen_futures::spawn_local(actor::run(config, commands, events, quit));
}

#[cfg(target_family = "wasm")]
pub(crate) mod browser {
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen(inline_js = "
        export function salveAcquireTabLock(name) {
            if (!navigator.locks) return Promise.resolve(true);
            return new Promise((resolve) => {
                navigator.locks.request(name, { ifAvailable: true }, (lock) => {
                    resolve(lock !== null);
                    // A trava dura enquanto a aba existir.
                    return lock ? new Promise(() => {}) : undefined;
                });
            });
        }
        export function salveDeleteDatabases(prefix, keep) {
            indexedDB.databases?.().then((all) => {
                for (const { name } of all) {
                    const kept = keep !== undefined && name?.startsWith(keep);
                    if (name && name.startsWith(prefix) && !kept) indexedDB.deleteDatabase(name);
                }
            }).catch(() => {});
        }
        export function salveOAuthCallback(name) {
            const channel = new BroadcastChannel(name);
            return new Promise((resolve) => {
                channel.onmessage = (event) => { channel.close(); resolve(String(event.data)); };
            });
        }
    ")]
    extern "C" {
        #[wasm_bindgen(js_name = salveAcquireTabLock, catch)]
        pub(crate) fn acquire_tab_lock(name: &str) -> Result<js_sys::Promise, JsValue>;

        /// Começa a escutar já na chamada, antes de a página de autorização abrir.
        #[wasm_bindgen(js_name = salveOAuthCallback, catch)]
        pub(crate) fn oauth_callback(name: &str) -> Result<js_sys::Promise, JsValue>;

        /// Apaga os bancos cujo nome começa com `prefix`, menos os que começam com `keep`.
        #[wasm_bindgen(js_name = salveDeleteDatabases)]
        pub(crate) fn delete_databases(prefix: &str, keep: Option<&str>);
    }

    pub(crate) async fn resolve(promise: Result<js_sys::Promise, JsValue>) -> Option<JsValue> {
        wasm_bindgen_futures::JsFuture::from(promise.ok()?).await.ok()
    }
}
