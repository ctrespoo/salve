//! Platform startup uses a dedicated thread on Windows and `spawn_local` on the Web.

use crate::{Config, actor};
use futures_channel::mpsc::{self, UnboundedSender};
use salve_api::{Backend, Command, Connected, Event, Frame, Rect, RequestId, TrackId, VideoMethod};
use salve_api::{Failure, FailureKind, VideoOutput};
use std::rc::Rc;

/// Prefix for the per-request OAuth channel. The callback page appends a dot and the returned state.
pub const OAUTH_CHANNEL: &str = "salve-oauth";

/// Storage failure `detail` when another tab already holds the account lock.
pub const TAB_LOCKED: &str = "another-tab";

struct Handle {
    commands: UnboundedSender<(RequestId, Command)>,
    events: UnboundedSender<Event>,
    video: Rc<dyn VideoOutput>,
}

impl Backend for Handle {
    fn send(&self, request: RequestId, command: Command) {
        if self.commands.unbounded_send((request, command)).is_err() {
            let failure = Failure::new(FailureKind::Unexpected, "The core stopped");
            // No event receiver is still listening.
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

/// Start services on the UI thread.
///
/// The saved session is restored automatically. Watch [`Event::Session`] for progress.
pub fn start(config: Config) -> Connected {
    launch_core(config).0
}

/// Like [`start`], with a handle for graceful shutdown when the app closes.
#[cfg(not(target_family = "wasm"))]
pub fn start_with_shutdown(config: Config) -> (Connected, Shutdown) {
    let (connected, quit) = launch_core(config);
    (connected, Shutdown { quit })
}

/// Request shutdown of the core.
#[cfg(not(target_family = "wasm"))]
pub struct Shutdown {
    quit: UnboundedSender<actor::Quit>,
}

#[cfg(not(target_family = "wasm"))]
impl Shutdown {
    /// Leave the call, hand pending sends to the persistent queue and stop sync without signing out. Block
    /// until completion or `limit` and return `false` on timeout.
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
    // Large SDK futures can exceed the default 1 MiB Windows stack.
    const STACK: usize = 8 << 20;
    let report = events.clone();
    let thread = std::thread::Builder::new().name("salve-core".into()).stack_size(STACK);
    let spawned = thread.spawn(move || {
        let runtime =
            tokio::runtime::Builder::new_multi_thread().enable_all().thread_stack_size(STACK).build();
        match runtime {
            Ok(runtime) => {
                let finished = runtime.block_on(actor::run(config, commands, events, quit));
                // Release pending SDK tasks and database handles before the caller
                // reopens the profile, applies an update or removes a test profile.
                drop(runtime);
                if let Some(done) = finished {
                    let _ = done.send(());
                }
            }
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
    wasm_bindgen_futures::spawn_local(async move {
        let _ = actor::run(config, commands, events, quit).await;
    });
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
                    // Hold the lock for the lifetime of the tab.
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
    ")]
    extern "C" {
        #[wasm_bindgen(js_name = salveAcquireTabLock, catch)]
        pub(crate) fn acquire_tab_lock(name: &str) -> Result<js_sys::Promise, JsValue>;

        /// Delete databases whose names start with `prefix`, except those starting with `keep`.
        #[wasm_bindgen(js_name = salveDeleteDatabases)]
        pub(crate) fn delete_databases(prefix: &str, keep: Option<&str>);
    }

    use crate::error::{self, Result as CoreResult};
    use futures_channel::oneshot;
    use url::Url;
    use web_sys::{BroadcastChannel, MessageEvent};

    /// Scope the listener to one attempt. Dropping a cancelled login must
    /// release the browser channel even when the callback tab never opens.
    pub(crate) struct OAuthCallback {
        channel: BroadcastChannel,
        _handler: Closure<dyn FnMut(MessageEvent)>,
    }

    impl Drop for OAuthCallback {
        fn drop(&mut self) {
            self.channel.set_onmessage(None);
            self.channel.close();
        }
    }

    impl OAuthCallback {
        pub(crate) fn listen(redirect: &Url, state: &str) -> CoreResult<(Self, oneshot::Receiver<Url>)> {
            let channel = BroadcastChannel::new(&format!("{}.{state}", super::OAUTH_CHANNEL))
                .map_err(|_| error::unexpected("Cannot open the authorization channel"))?;
            let (sender, receiver) = oneshot::channel();
            let mut pending = Some(sender);
            let expected = redirect.clone();
            let handler = Closure::new(move |event: MessageEvent| {
                let Some(url) = event.data().as_string().and_then(|s| Url::parse(&s).ok()) else { return };
                // The SDK still validates the authorization state and response.
                if url.origin() == expected.origin()
                    && url.path() == expected.path()
                    && let Some(sender) = pending.take()
                {
                    let _ = sender.send(url);
                }
            });
            channel.set_onmessage(Some(handler.as_ref().unchecked_ref()));
            Ok((Self { channel, _handler: handler }, receiver))
        }
    }

    pub(crate) async fn resolve(promise: Result<js_sys::Promise, JsValue>) -> Option<JsValue> {
        wasm_bindgen_futures::JsFuture::from(promise.ok()?).await.ok()
    }
}
