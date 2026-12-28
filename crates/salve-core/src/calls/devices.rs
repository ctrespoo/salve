//! Persist audio and video device choices across launches. The vault is the only store the core shares
//! across platforms. These settings survive sign-out.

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
    /// Fall back to the system default on an unreadable preference.
    pub(super) fn load(store: &dyn SecretStore) -> Self {
        let json = store
            .get(KEY)
            .inspect_err(|error| log::warn!(error:? = error; "Could not load media device settings"));
        let json = json.ok().flatten();
        json.and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
    }

    pub(super) fn save(&self, store: &dyn SecretStore) {
        match serde_json::to_string(self) {
            Ok(json) => {
                if let Err(error) = store.set(KEY, &json) {
                    log::warn!(error:? = error; "Could not save media device settings");
                }
            }
            Err(error) => log::warn!(error:? = error; "Could not serialize media device settings"),
        }
    }

    /// Restore previous choices in the engine, using defaults for missing devices.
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
