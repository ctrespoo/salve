use super::*;
use gpui_kit::{AnyWindowHandle, Global, relative};

/// Application startup state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplashState {
    Checking,
    Downloading { percent: Option<u8> },
    Restarting,
    Done,
}

#[derive(Default)]
pub(super) struct Ui {
    pub splash: Option<AnyWindowHandle>,
}
impl Global for Ui {}

pub(super) fn initialize(cx: &mut App) {
    if cx.has_global::<Ui>() {
        return;
    }
    cx.set_global(Ui::default());
    if let Err(err) = cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../../../design/fonts/Manrope.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../fonts/Text.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../fonts/Display.ttf").as_slice()),
    ]) {
        log::error!("Manrope: {err}");
    }
    gpui_kit::init(cx);
    // GPUI's Web text editor binds these to multi-cursor actions before
    // capture_key_down. Let the app handle them even with a focused draft.
    #[cfg(target_arch = "wasm32")]
    cx.bind_keys(
        ["shift-alt-up", "shift-alt-down"]
            .map(|key| gpui_kit::KeyBinding::new(key, gpui_kit::NoAction {}, Some("Input"))),
    );
}

struct Splash {
    focus: FocusHandle,
    state: SplashState,
    texts: &'static Texts,
    colors: Palette,
    light: bool,
    reduced: bool,
    windows: bool,
    step: u32,
}

/// Open the update window. Keep polling brief because it runs on the UI thread. Call `done` exactly once on
/// completion. Closing the window manually stops polling.
pub fn open_splash(
    platform: Rc<dyn Platform>,
    mut poll: Box<dyn FnMut() -> SplashState>,
    done: Box<dyn FnOnce(&mut App)>,
    cx: &mut App,
) {
    initialize(cx);
    let state = poll();
    if state == SplashState::Done {
        done(cx);
        return;
    }
    let theme = platform.read_setting("theme");
    let light = theme.as_deref() == Some("light")
        || theme.as_deref() == Some("system") && platform.system_prefers_dark() == Some(false);
    let language = Language::from_setting(platform.read_setting("language").as_deref());
    let reduced = platform.read_setting("reduced").as_deref() == Some("1");
    let options = WindowOptions {
        is_resizable: false,
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(408.), px(316.)), cx))),
        titlebar: Some(TitlebarOptions {
            appears_transparent: true,
            title: Some("Salve".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let opening = gpui_kit::open_window(options, cx, move |w, cx| {
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        cx.new(|_| Splash {
            focus,
            state,
            texts: language.texts(),
            colors: Palette::new(light),
            light,
            reduced,
            windows: platform.kind() == PlatformKind::Windows,
            step: 0,
        })
    });
    cx.spawn(async move |cx| {
        let (handle, view) = match opening.await {
            Ok(pair) => pair,
            Err(e) => {
                log::error!("Salve: {e}");
                cx.update(done);
                return;
            }
        };
        let weak = view.downgrade();
        drop(view);
        loop {
            cx.background_executor().timer(Duration::from_millis(60)).await;
            let Ok(finished) = weak.update(cx, |s, cx| {
                let next = poll();
                if next == SplashState::Done {
                    return true;
                }
                if s.state != next
                    || (!s.reduced && !matches!(next, SplashState::Downloading { percent: Some(_) }))
                {
                    s.state = next;
                    s.step = (s.step + 1) % 40;
                    cx.notify();
                }
                false
            }) else {
                return;
            };
            if finished {
                break;
            }
        }
        cx.update(move |cx| {
            cx.global_mut::<Ui>().splash = Some(handle);
            done(cx);
            if let Some(window) = cx.global_mut::<Ui>().splash.take() {
                let _ = window.update(cx, |_, w, _| w.remove_window());
            }
        });
    })
    .detach();
    cx.activate(true);
}

impl Render for Splash {
    fn render(&mut self, w: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.colors;
        let t = self.texts;
        let (status, percent) = match self.state {
            SplashState::Checking => (t.splash_check, None),
            SplashState::Downloading { percent } => (t.splash_download, percent.map(|v| v.min(100))),
            SplashState::Restarting => (t.splash_restart, None),
            SplashState::Done => ("", None),
        };
        let fraction = percent.map_or(0.32, |n| f32::from(n) / 100.);
        let left = if percent.is_some() {
            0.
        } else if self.reduced {
            0.34
        } else {
            0.34 * (1. - (self.step as f32 * std::f32::consts::PI / 20.).cos())
        };
        col()
            .track_focus(&self.focus)
            .on_key_down(|e, w, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    w.remove_window();
                }
            })
            .size_full()
            .font_family("Salve Text")
            .bg(rgb(p.bg))
            .text_color(rgb(p.fg))
            .when(self.windows, |d| d.child(surface::caption(p, t, None, None, None)))
            .child(
                fill()
                    .items_center()
                    .justify_center()
                    .pb_10()
                    .child(brand(self.light, w.scale_factor() > 1.25))
                    .child(
                        row()
                            .mt_8()
                            .gap_3()
                            .child(bold(status, 16., p.fg))
                            .when_some(percent, |d, n| d.child(bold(format!("{n}%"), 16., p.accent))),
                    )
                    .child(
                        div().relative().mt_4().w(px(256.)).h(px(6.)).rounded_full().bg(rgb(p.soft)).child(
                            div()
                                .absolute()
                                .left(relative(left))
                                .w(relative(fraction))
                                .h_full()
                                .rounded_full()
                                .bg(rgb(SUN)),
                        ),
                    ),
            )
    }
}
