//! Cliente Web do teste de chamadas (`tests/calls/run.mjs`).

#[cfg(target_family = "wasm")]
mod call_common;

#[cfg(target_family = "wasm")]
mod web {
    use super::call_common::Client;
    use salve_api::{Rect, TrackId};
    use salve_core::{BrowserSecrets, CallSetup, Config, DefaultChannels, OAuthRedirect};
    use std::{rc::Rc, sync::Arc};
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    pub struct Harness {
        client: Client,
        video: Rc<dyn salve_api::VideoOutput>,
    }

    #[wasm_bindgen]
    impl Harness {
        #[wasm_bindgen(constructor)]
        pub fn new(server: String, origin: String) -> Result<Harness, String> {
            console_error_panic_hook::set_once();
            let page: url::Url = origin.parse().map_err(|error| format!("{error}"))?;
            let (engine, events) = salve_calls::Engine::new();
            let connected = salve_core::start(Config {
                app_name: "Salve (teste)".into(),
                client_uri: page.clone(),
                device_name: "Salve teste".into(),
                data_dir: "salve-rtc-test".into(),
                secrets: Arc::new(BrowserSecrets),
                redirect: OAuthRedirect::Page(page),
                default_channels: DefaultChannels::default(),
                calls: Some(CallSetup { engine: Box::new(engine), events }),
            });
            let video = connected.backend.video();
            Ok(Harness { client: Client::new(connected, server), video })
        }

        pub fn command(&mut self, line: &str) {
            self.client.command(line);
        }

        /// Eventos desde a última chamada, um JSON por linha.
        pub fn poll(&mut self) -> String {
            self.client.poll().iter().map(|event| format!("{event}\n")).collect()
        }

        /// Mostra o vídeo de uma faixa na posição pedida. `covers` são retângulos `[x, y, l, a, ...]`.
        pub fn place(&self, track: &str, slot: u32, covers: &[f32]) {
            let area = Rect { x: 10.0 + 330.0 * slot as f32, y: 40.0, width: 320.0, height: 180.0 };
            let covers: Vec<Rect> = covers
                .chunks_exact(4)
                .map(|cover| Rect { x: cover[0], y: cover[1], width: cover[2], height: cover[3] })
                .collect();
            self.video.place(&TrackId::new(track), Some(area), area, 8.0, &covers);
        }
    }
}
