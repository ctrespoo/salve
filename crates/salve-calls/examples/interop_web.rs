//! Lado Web do teste de interoperabilidade: o motor de verdade, comandado por `tests/interop/run.mjs`.

#[cfg(target_arch = "wasm32")]
mod web {
    use salve_api::{Rect, ShareAudio, ShareState, TrackId, VideoOutput};
    use salve_calls::{
        CallEngine, Connect, ConnectionId, Engine, EngineEvent, EngineEvents, ParticipantId, TrackSource,
    };
    use std::{collections::BTreeMap, rc::Rc};
    use wasm_bindgen::prelude::*;

    fn key(identity: &str, index: u8) -> [u8; 32] {
        let mut out = [index; 32];
        for (target, byte) in out.iter_mut().zip(identity.bytes().cycle()) {
            *target ^= byte;
        }
        out
    }

    #[wasm_bindgen]
    pub struct Harness {
        engine: Engine,
        events: EngineEvents<EngineEvent>,
        video: Rc<dyn VideoOutput>,
        videos: BTreeMap<String, TrackId>,
        identity: String,
    }

    #[wasm_bindgen]
    impl Harness {
        #[wasm_bindgen(constructor)]
        pub fn new(identity: String) -> Harness {
            // "broken" simula um trabalhador de E2EE que o servidor não entrega.
            let (engine, events) = if identity == "broken" {
                Engine::with_worker_url("/missing-worker.mjs")
            } else {
                Engine::new()
            };
            let video = engine.video();
            Harness { engine, events, video, videos: BTreeMap::new(), identity }
        }

        pub fn connect(&self, url: String, token: String, encrypted: bool) {
            self.engine.connect(Connect {
                connection: ConnectionId(self.identity.as_str().into()),
                url,
                token,
                publish: true,
                encrypted,
            });
        }

        pub fn command(&mut self, line: &str) {
            let words: Vec<&str> = line.split_whitespace().collect();
            let engine = &self.engine;
            match words.as_slice() {
                ["key", identity, index] => {
                    let index = index.parse().unwrap_or(0);
                    engine.set_key(&ParticipantId((*identity).into()), index, &key(identity, index));
                }
                ["use", index] => engine.use_sender_key(index.parse().unwrap_or(0)),
                ["mic", on] => engine.set_microphone(*on == "on"),
                ["camera", on] => engine.set_camera(*on == "on"),
                ["deafen", on] => engine.set_deafened(*on == "on"),
                ["share", audio] => engine
                    .start_share(None, if *audio == "none" { ShareAudio::None } else { ShareAudio::System }),
                ["stopshare"] => engine.stop_share(),
                ["devices"] => engine.refresh_devices(),
                ["watch" | "unwatch", who] => {
                    if let Some(track) = self.videos.get(&format!("{who}:Screen")) {
                        engine.set_watching(track, words[0] == "watch");
                    }
                }
                ["place", label] => {
                    if let Some(track) = self.videos.get(*label) {
                        let area = Rect { x: 10.0, y: 10.0, width: 320.0, height: 180.0 };
                        let clip = Rect { x: 10.0, y: 10.0, width: 300.0, height: 180.0 };
                        self.video.place(track, Some(area), clip, 12.0, &[]);
                    }
                }
                ["leave"] => engine.leave(),
                _ => {}
            }
        }

        /// Eventos desde a última chamada, um por linha.
        pub fn poll(&mut self) -> String {
            let mut out = String::new();
            while let Ok(event) = self.events.try_recv() {
                match &event {
                    EngineEvent::TrackPublished { track, source, participant, .. }
                        if matches!(source, TrackSource::Camera | TrackSource::Screen) =>
                    {
                        self.videos.insert(format!("{}:{source:?}", participant.0), track.clone());
                    }
                    EngineEvent::Camera(Some(track)) => {
                        self.videos.insert("me:Camera".into(), track.clone());
                    }
                    EngineEvent::Share(ShareState::On { preview: Some(track), .. }) => {
                        self.videos.insert("me:Screen".into(), track.clone());
                    }
                    _ => {}
                }
                out.push_str(&format!("event {event:?}\n"));
            }
            out
        }

        /// Identificador da faixa e tamanho de um vídeo, para o teste olhar os pixels.
        pub fn track(&self, label: &str) -> Option<String> {
            self.videos.get(label).map(|track| track.as_str().to_owned())
        }

        pub fn size(&self, label: &str) -> Option<String> {
            let (width, height) = self.video.size(self.videos.get(label)?)?;
            Some(format!("{width}x{height}"))
        }
    }
}
