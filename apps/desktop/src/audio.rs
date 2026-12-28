//! Audio output for interface sounds and received voice messages.

use crate::{
    opus::{OpusSource, is_ogg_opus},
    stretch::{Pace, Stretch},
};
use rodio::{
    Decoder, DeviceSinkBuilder, MixerDeviceSink, Source,
    cpal::{
        self,
        traits::{DeviceTrait as _, HostTrait as _},
    },
};
use salve_api::{PlayerState, PlayerStatus, Sound};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::Cursor,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};

struct Output {
    sink: MixerDeviceSink,
    device: Option<String>,
    broken: Arc<AtomicBool>,
}

/// Use the selected output or fall back to the system default if it disappeared. Device IDs match those in
/// call settings.
fn output_device(selected: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    selected.and_then(|id| device_by_id(&host, id)).or_else(|| host.default_output_device())
}

/// Find an active input or output by the ID that call settings use.
pub(crate) fn device_by_id(host: &cpal::Host, id: &str) -> Option<cpal::Device> {
    host.device_by_id(&cpal::DeviceId(cpal::HostId::Wasapi, id.to_owned()))
}

fn device_id(device: &cpal::Device) -> Option<String> {
    Some(device.id().ok()?.1)
}

impl Output {
    fn open(device: cpal::Device) -> Option<Self> {
        let id = device_id(&device);
        let broken = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&broken);
        let opened = DeviceSinkBuilder::from_device(device).and_then(|builder| {
            builder
                .with_error_callback(move |error| {
                    log::warn!(error:? = error; "Audio output failed");
                    flag.store(true, Ordering::Relaxed);
                })
                .open_stream()
        });
        match opened {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                Some(Self { sink, device: id, broken })
            }
            Err(error) => {
                log::warn!(error:? = error; "Could not open audio output");
                None
            }
        }
    }
}

struct Voice {
    id: Arc<str>,
    mime: String,
    bytes: Arc<[u8]>,
    player: rodio::Player,
    from_ms: u64,
    pace: Arc<Pace>,
}

impl Voice {
    fn position_ms(&self) -> u64 {
        self.from_ms + self.pace.consumed_ms()
    }
}

pub struct Audio {
    /// Selected output. `None` follows the system default.
    selected: RefCell<Option<String>>,
    output: RefCell<Option<Output>>,
    sounds: RefCell<HashMap<Sound, rodio::Player>>,
    voice: RefCell<Option<Voice>>,
    speed: Arc<AtomicU32>,
    /// Playback volume. Tests can lower it.
    volume: Cell<f32>,
}

impl Default for Audio {
    fn default() -> Self {
        Self {
            selected: RefCell::default(),
            output: RefCell::default(),
            sounds: RefCell::default(),
            voice: RefCell::default(),
            speed: Arc::new(AtomicU32::new(1.0f32.to_bits())),
            volume: Cell::new(1.0),
        }
    }
}

impl Audio {
    pub fn new() -> Self {
        let audio = Self::default();
        // Open the device early to avoid delaying the first sound.
        audio.follow_device();
        audio
    }

    pub fn set_output_device(&self, device: Option<&str>) {
        *self.selected.borrow_mut() = device.map(str::to_owned);
        self.follow_device();
        // When the default device is already open, report the missing selection even if no device needs
        // reopening.
        let output = self.output.borrow();
        let current = output.as_ref().and_then(|out| out.device.as_deref());
        if device.is_some() && current != device {
            log::warn!("Requested output differs from the active output");
        }
    }

    pub fn set_speed(&self, speed: f32) {
        self.speed.store(speed.clamp(0.5, 3.0).to_bits(), Ordering::Relaxed);
    }

    /// Reopen a changed or failed output and move active playback to it.
    fn follow_device(&self) {
        let device = output_device(self.selected.borrow().as_deref());
        let id = device.as_ref().and_then(device_id);
        let stale = self
            .output
            .borrow()
            .as_ref()
            .is_none_or(|out| out.device != id || out.broken.load(Ordering::Relaxed));
        if !stale {
            return;
        }
        if let Some(selected) = self.selected.borrow().as_deref()
            && id.as_deref() != Some(selected)
        {
            log::warn!("Selected audio output unavailable, using system default");
        }
        let Some(device) = device else {
            log::warn!("No audio output");
            // Report a voice note as failed instead of playing into nothing.
            self.voice.borrow_mut().take_if(|voice| !voice.player.empty());
            self.output.borrow_mut().take();
            return;
        };
        let before = self.output.replace(Output::open(device));
        if before.is_none() {
            return;
        }
        // Resume loops. Short sounds would already have ended.
        let ringing: Vec<Sound> = self.sounds.borrow().keys().copied().filter(|s| s.repeats()).collect();
        self.sounds.borrow_mut().clear();
        for sound in ringing {
            self.play_sound(sound);
        }
        // A finished note stays, so that its end is still reported.
        let voice = self.voice.borrow_mut().take_if(|voice| !voice.player.empty());
        if let Some(voice) = voice {
            let (paused, from) = (voice.player.is_paused(), voice.position_ms());
            self.play_voice(&voice.id, &voice.mime, voice.bytes, from);
            if paused {
                self.pause_voice();
            }
        }
    }

    /// Create a new `Player` on the current output.
    fn connect(&self) -> Option<rodio::Player> {
        self.follow_device();
        let output = self.output.borrow();
        let player = rodio::Player::connect_new(output.as_ref()?.sink.mixer());
        player.set_volume(self.volume.get());
        Some(player)
    }

    pub fn play_sound(&self, sound: Sound) {
        if sound.repeats() && self.sounds.borrow().contains_key(&sound) {
            return;
        }
        let source = match Decoder::new_wav(Cursor::new(salve_ui::sound_bytes(sound))) {
            Ok(source) => source,
            Err(error) => return log::warn!(error:? = error; "Invalid application sound"),
        };
        let Some(player) = self.connect() else {
            return log::warn!("No output available for application sound");
        };
        if sound.repeats() {
            player.append(source.buffered().repeat_infinite());
        } else {
            player.append(source);
        }
        if let Some(previous) = self.sounds.borrow_mut().insert(sound, player) {
            // Overlap repeated short sounds so the previous one can finish.
            previous.detach();
        }
    }

    pub fn stop_sound(&self, sound: Sound) {
        let Some(player) = self.sounds.borrow_mut().remove(&sound) else { return };
        // Fade out over 25 ms off the UI thread to avoid an audible click.
        let fade = std::thread::Builder::new().name("salve-sound".into()).spawn(move || {
            for step in (0..5u8).rev() {
                player.set_volume(f32::from(step) / 5.0);
                std::thread::sleep(Duration::from_millis(5));
            }
            player.stop();
        });
        // If the thread cannot start, dropping the `Player` here also stops playback.
        if let Err(error) = fade {
            log::warn!(error:? = error; "Sound stopped without a fade");
        }
    }

    pub fn play_voice(&self, id: &str, mime: &str, bytes: Arc<[u8]>, from_ms: u64) {
        self.voice.borrow_mut().take();
        let Some(player) = self.connect() else {
            return log::warn!("No output available for playback");
        };
        let mut from_ms = from_ms;
        let pace = Arc::new(Pace::new(Arc::clone(&self.speed)));
        if is_ogg_opus(&bytes) {
            match OpusSource::new(Arc::clone(&bytes), from_ms) {
                Ok(source) => player.append(Stretch::new(source, Arc::clone(&pace))),
                Err(error) => return log::warn!(error:? = error; "Invalid audio"),
            }
        } else {
            let length = bytes.len() as u64;
            let builder = Decoder::builder()
                .with_data(Cursor::new(Arc::clone(&bytes)))
                .with_byte_len(length)
                .with_seekable(true)
                .with_mime_type(mime);
            match builder.build() {
                Ok(mut source) => {
                    if from_ms > 0 && source.try_seek(Duration::from_millis(from_ms)).is_err() {
                        from_ms = 0;
                    }
                    player.append(Stretch::new(source, Arc::clone(&pace)));
                }
                Err(error) => return log::warn!(error:? = error; "Unsupported audio format"),
            }
        }
        let (id, mime) = (Arc::from(id), mime.to_owned());
        *self.voice.borrow_mut() = Some(Voice { id, mime, bytes, player, from_ms, pace });
    }

    pub fn pause_voice(&self) {
        if let Some(voice) = &*self.voice.borrow() {
            voice.player.pause();
        }
    }

    pub fn resume_voice(&self) {
        // The output may have died or changed while paused.
        self.follow_device();
        if let Some(voice) = &*self.voice.borrow() {
            voice.player.play();
        }
    }

    pub fn stop_voice(&self) {
        self.voice.borrow_mut().take();
    }

    pub fn voice_status(&self) -> Option<PlayerStatus> {
        // The output can die during playback, for example when a headset is unplugged.
        if self.output.borrow().as_ref().is_some_and(|out| out.broken.load(Ordering::Relaxed)) {
            self.follow_device();
        }
        self.voice.borrow().as_ref().map(|voice| {
            let ended = voice.player.empty();
            PlayerStatus {
                id: Arc::clone(&voice.id),
                state: if ended {
                    PlayerState::Ended
                } else if voice.player.is_paused() {
                    PlayerState::Paused
                } else {
                    PlayerState::Playing
                },
                // Reset finished playback to the start for the next play action.
                position_ms: if ended { 0 } else { voice.position_ms() },
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_embedded_sound_decodes() {
        for &sound in salve_ui::SOUNDS {
            let samples = Decoder::new_wav(Cursor::new(salve_ui::sound_bytes(sound))).unwrap().count();
            assert!(samples > 9_000, "{sound:?}: {samples}");
        }
    }

    /// Exercise the real audio output at zero volume.
    #[test]
    #[ignore = "requires an audio output"]
    fn voice_keeps_its_position_across_speed_and_device() {
        let audio = Audio::new();
        audio.volume.set(0.0);
        let mut encoder = crate::opus::VoiceEncoder::new(false).unwrap();
        encoder.push(&vec![0.1; 48_000 * 6]).unwrap();
        let file: Arc<[u8]> = encoder.finish().unwrap().into();
        let wait = || std::thread::sleep(Duration::from_secs(1));
        let position = || audio.voice_status().unwrap().position_ms;
        audio.play_voice("voz", "audio/ogg", file, 0);
        wait();
        let normal = position();
        assert!((700..1_300).contains(&normal), "{normal}");
        audio.set_speed(2.0);
        wait();
        let fast = position() - normal;
        assert!((1_600..2_400).contains(&fast), "{fast}");
        // Falling back to the default output preserves the playback position.
        audio.set_output_device(Some("nenhum"));
        audio.set_output_device(None);
        audio.pause_voice();
        assert!(position() >= normal + fast - 100);
        assert_eq!(audio.voice_status().unwrap().state, PlayerState::Paused);
        let paused = position();
        audio.resume_voice();
        wait();
        assert!(position() > paused);
        // A failed output is replaced when playback resumes, and while it is playing.
        let broken = || audio.output.borrow().as_ref().unwrap().broken.load(Ordering::Relaxed);
        let fail = || audio.output.borrow().as_ref().unwrap().broken.store(true, Ordering::Relaxed);
        audio.pause_voice();
        fail();
        audio.resume_voice();
        assert!(!broken());
        fail();
        assert_eq!(audio.voice_status().unwrap().state, PlayerState::Playing);
        assert!(!broken());
        audio.stop_voice();
        assert!(audio.voice_status().is_none());
        audio.play_sound(Sound::Deafened);
        audio.play_sound(Sound::Calling);
        audio.stop_sound(Sound::Calling);
    }
}
