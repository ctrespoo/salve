//! Aparelhos de áudio e vídeo escolhidos, lembrados entre aberturas. Ficam no cofre por ser o único
//! armazenamento que o núcleo tem nas duas plataformas; sobrevivem à saída da conta.

use crate::{CallEngineHandle, SecretStore};
use salve_api::MediaDeviceId;
use serde::{Deserialize, Serialize};

const KEY: &str = "devices";

#[derive(Default, Serialize, Deserialize)]
pub(super) struct Selected {
    pub(super) microphone: Option<String>,
    pub(super) speaker: Option<String>,
    pub(super) camera: Option<String>,
}

impl Selected {
    /// Uma preferência ilegível só volta ao padrão do sistema.
    pub(super) fn load(store: &dyn SecretStore) -> Self {
        let json = store.get(KEY).inspect_err(|error| log::warn!("aparelhos não lidos: {error}"));
        let json = json.ok().flatten();
        json.and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
    }

    pub(super) fn save(&self, store: &dyn SecretStore) {
        match serde_json::to_string(self) {
            Ok(json) => {
                if let Err(error) = store.set(KEY, &json) {
                    log::warn!("aparelhos não lembrados: {error}");
                }
            }
            Err(error) => log::warn!("aparelhos não lembrados: {error}"),
        }
    }

    /// Entrega ao motor o que foi escolhido antes. Um aparelho que sumiu cai no padrão.
    pub(super) fn apply(&self, engine: &CallEngineHandle) {
        let id = |name: &String| MediaDeviceId::new(name.as_str());
        if let Some(microphone) = &self.microphone {
            engine.select_microphone(Some(&id(microphone)));
        }
        if let Some(speaker) = &self.speaker {
            engine.select_speaker(Some(&id(speaker)));
        }
        if let Some(camera) = &self.camera {
            engine.select_camera(Some(&id(camera)));
        }
    }
}
