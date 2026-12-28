//! Initialize the platform, services and main window.

use crate::{js, platform::Web};
use gpui_kit::{App, component::Theme};
use salve_core::{BrowserSecrets, CallSetup, Config, OAuthRedirect};
use std::{rc::Rc, sync::Arc};
use url::Url;
use wasm_bindgen::prelude::*;

fn config(platform: &dyn salve_api::Platform) -> Result<Config, JsValue> {
    let site = Url::parse(&js::web_client_url()?).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let callback = site.join("oauth.html").map_err(|error| JsValue::from_str(&error.to_string()))?;
    let (engine, events) = salve_calls::Engine::new();
    Ok(Config {
        app_name: Arc::from("Salve"),
        client_uri: site,
        device_name: Arc::from("Salve (Web)"),
        data_dir: "salve".into(),
        secrets: Arc::new(BrowserSecrets),
        redirect: OAuthRedirect::Page(callback),
        privacy: platform.chat_privacy(),
        calls: Some(CallSetup { engine: Box::new(engine), events }),
    })
}

/// Font registered by the UI and bundled with the Web client.
const FONT: &str = "Salve Text";

/// Select the bundled font before the UI registers it.
///
/// The browser renderer cannot access system fonts. GPUI panics when a requested family has no fallback.
/// `gpui_kit::init` looks up the default monospace font once any font is registered. Initialize it once
/// with no fonts, then set both themes' font families before the UI initializes it again.
fn prepare_fonts(cx: &mut App) {
    gpui_kit::init(cx);
    Theme::update(cx, |theme| {
        theme.font_family = FONT.into();
        theme.mono_font_family = FONT.into();
        for config in [&mut theme.light_theme, &mut theme.dark_theme] {
            let config = Rc::make_mut(config);
            config.font_family = Some(FONT.into());
            config.mono_font_family = Some(FONT.into());
        }
    });
}

#[wasm_bindgen(start)]
pub fn start() {
    gpui_kit::platform::web_init();
    gpui_kit::application().with_assets(salve_ui::Assets).run(|cx| {
        let platform = Web::new();
        match config(&platform) {
            Ok(config) => {
                let connected = salve_core::start(config);
                prepare_fonts(cx);
                salve_ui::open(Rc::new(platform), connected, cx);
                if let Err(error) = js::app_ready() {
                    log::warn!("could not notify the loading screen: {error:?}");
                }
            }
            // Leave loading incomplete so the page displays the failure.
            Err(error) => wasm_bindgen::throw_val(error),
        }
    });
}
