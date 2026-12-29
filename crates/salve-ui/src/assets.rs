use gpui_kit::{AssetSource, Result, SharedString};
use salve_api::Sound;
use std::borrow::Cow;

// Keep the preferences order and the exhaustive mapping to embedded cues in sync.
macro_rules! sound_bank {
    ($($cue:ident => $file:literal),+ $(,)?) => {
        /// Bundled interface sounds in settings order.
        pub const SOUNDS: &[Sound] = &[$(Sound::$cue),+];

        /// Original PCM WAVE data, shared by the browser and desktop players.
        pub const fn sound_bytes(sound: Sound) -> &'static [u8] {
            match sound {
                $(Sound::$cue => include_bytes!(concat!("../../../design/sounds/", $file, ".wav")),)+
            }
        }
    };
}

sound_bank! {
    Message => "message",
    IncomingCall => "incoming-call",
    Calling => "calling",
    JoinRoom => "join-room",
    LeaveRoom => "leave-room",
    Deafened => "deafened",
    Undeafened => "undeafened",
    Disconnected => "disconnected",
    MicrophoneOn => "microphone-on",
    MicrophoneOff => "microphone-off",
    ShareStarted => "share-started",
    ShareEnded => "share-ended",
}

static FILES: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/embedded.rs"));

/// Bundled UI assets. Use with `application().with_assets(Assets)`.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        let path = match path {
            "icons/close.svg" => "icons/x.svg",
            "icons/loader.svg" => "icons/loader-circle.svg",
            other => other,
        };
        let found = FILES.binary_search_by_key(&path, |(name, _)| *name).ok();
        Ok(found.map(|index| Cow::Borrowed(FILES[index].1)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let names = FILES.iter().map(|(name, _)| *name).filter(|name| name.starts_with(path));
        Ok(names.map(SharedString::from).collect())
    }
}

#[test]
fn kit_icons_are_embedded() {
    for name in [
        "eye",
        "eye-off",
        "check",
        "close",
        "search",
        "loader",
        "loader-circle",
        "chevron-down",
        "minus",
        "square",
        "copy",
        "x",
    ] {
        assert!(Assets.load(&format!("icons/{name}.svg")).unwrap().is_some(), "{name}");
    }
}

#[test]
fn packaged_resources_exclude_demo_data() {
    assert!(FILES.windows(2).all(|v| v[0].0 < v[1].0));
    for name in ["brand/symbol.png", "art/lajes.png", "icons/mic.svg", "fonts/Manrope.ttf"] {
        assert!(Assets.load(name).unwrap().is_some_and(|b| !b.is_empty()), "{name}");
    }
    for (index, &sound) in SOUNDS.iter().enumerate() {
        assert!(!SOUNDS[..index].contains(&sound));
        assert!(sound_bytes(sound).starts_with(b"RIFF"), "{sound:?}");
    }
    assert!(!FILES.iter().any(|v| matches!(v.0, "art/curva.png" | "art/retratos.png")));
}
