//! Ponto de entrada: monta a plataforma, os serviços e a janela.

use crate::{js, platform::Web};
use gpui_kit::{App, component::Theme};
use salve_api::Platform as _;
use salve_core::{BrowserSecrets, CallSetup, Config, DefaultChannels, OAuthRedirect};
use std::{rc::Rc, sync::Arc};
use url::Url;
use wasm_bindgen::prelude::*;

fn config(language: Option<&str>) -> Result<Config, JsValue> {
    let site = Url::parse(&js::origin()?).map_err(|error| JsValue::from_str(&error.to_string()))?;
    let callback = site.join("/oauth.html").map_err(|error| JsValue::from_str(&error.to_string()))?;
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
    Ok(Config {
        app_name: Arc::from("Salve"),
        client_uri: site,
        device_name: Arc::from("Salve (Web)"),
        data_dir: "salve".into(),
        secrets: Arc::new(BrowserSecrets),
        redirect: OAuthRedirect::Page(callback),
        default_channels,
        calls: Some(CallSetup { engine: Box::new(engine), events }),
    })
}

/// Fonte que a interface registra; é a única que existe no navegador.
const FONT: &str = "Salve Text";

/// Faz o tema usar só a fonte embutida, antes de a interface registrar as fontes dela.
///
/// No navegador não há fontes do sistema, e o GPUI entra em pânico ao procurar uma família
/// ausente sem alternativa. O `gpui_kit::init` procura a monoespaçada padrão assim que existe
/// alguma fonte. Iniciado antes, sem fontes, ele não procura nada; com as famílias já escolhidas
/// na configuração dos dois temas, a segunda inicialização (a da interface) também não.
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
        match config(platform.read_setting("language").as_deref()) {
            Ok(config) => {
                let connected = salve_core::start(config);
                prepare_fonts(cx);
                salve_ui::open(Rc::new(platform), connected, cx);
                if let Err(error) = js::app_ready() {
                    log::warn!("a tela de carregamento não foi avisada: {error:?}");
                }
            }
            // A página mostra a falha: o carregamento nunca é dado por concluído.
            Err(error) => wasm_bindgen::throw_val(error),
        }
    });
}
