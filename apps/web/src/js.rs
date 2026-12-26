//! Declarações de `js/platform.js`. Toda função pode falhar e por isso usa `catch`.

use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/js/platform.js")]
extern "C" {
    #[wasm_bindgen(catch)]
    pub fn read_setting(key: &str) -> Result<Option<String>, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn write_setting(key: &str, value: &str) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    pub fn open_url(url: &str) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    pub fn origin() -> Result<String, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn prefers_dark() -> Result<bool, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn now_ms() -> Result<f64, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn utc_offset_minutes(timestamp: f64) -> Result<f64, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn app_ready() -> Result<(), JsValue>;

    // Sem `async`: a função precisa rodar já, dentro do gesto, e não no primeiro `poll`.
    #[wasm_bindgen(catch)]
    pub fn pick_files(accept: &str, multiple: bool, max_bytes: f64) -> Result<js_sys::Promise, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn save_file(name: &str, bytes: &[u8]) -> Result<(), JsValue>;

    #[wasm_bindgen(catch)]
    pub fn load_sound(id: u32, bytes: &[u8]) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    pub fn play_sound(id: u32, repeat: bool) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    pub fn stop_sound(id: u32) -> Result<(), JsValue>;

    #[wasm_bindgen(catch)]
    pub fn set_output_device(id: &str) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    pub fn set_speed(speed: f32) -> Result<(), JsValue>;

    #[wasm_bindgen(catch)]
    pub fn play_audio(id: &str, mime: &str, bytes: &[u8], from_ms: f64) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    pub fn pause_audio() -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    pub fn audio_status() -> Result<Option<js_sys::Array>, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn open_video(mime: &str, bytes: &[u8], close_label: &str) -> Result<(), JsValue>;

    #[wasm_bindgen(catch)]
    pub fn start_recording() -> Result<js_sys::Promise, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn recording_level(session: &JsValue) -> Result<f64, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn recording_elapsed_ms(session: &JsValue) -> Result<f64, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn recording_paused(session: &JsValue) -> Result<bool, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn pause_recording(session: &JsValue) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    pub fn resume_recording(session: &JsValue) -> Result<(), JsValue>;
    #[wasm_bindgen(catch)]
    pub fn preview_recording(session: &JsValue) -> Result<js_sys::Promise, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn finish_recording(session: &JsValue) -> Result<js_sys::Promise, JsValue>;
    #[wasm_bindgen(catch)]
    pub fn cancel_recording(session: &JsValue) -> Result<(), JsValue>;

    #[wasm_bindgen(catch)]
    pub fn notify(title: &str, body: &str) -> Result<(), JsValue>;
}
