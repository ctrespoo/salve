//! Saída de áudio: sons do aplicativo e mensagens de voz recebidas.

use crate::opus::{OpusSource, is_ogg_opus};
use rodio::{
    Decoder, DeviceSinkBuilder, MixerDeviceSink, Source,
    cpal::traits::{DeviceTrait as _, HostTrait as _},
};
use salve_api::{PlayerStatus, Sound};
use std::{
    cell::RefCell,
    collections::HashMap,
    io::Cursor,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

fn wav(sound: Sound) -> &'static [u8] {
    macro_rules! embed {
        ($name:literal) => {
            include_bytes!(concat!("../../../design/sons/", $name, ".wav"))
        };
    }
    match sound {
        Sound::Message => embed!("mensagem"),
        Sound::IncomingCall => embed!("chamada-recebida"),
        Sound::Calling => embed!("chamando"),
        Sound::JoinRoom => embed!("entrar-na-sala"),
        Sound::LeaveRoom => embed!("sair-da-sala"),
        Sound::MicrophoneOn => embed!("microfone-ligado"),
        Sound::MicrophoneOff => embed!("microfone-desligado"),
        Sound::ShareStarted => embed!("transmissao-iniciada"),
        Sound::ShareEnded => embed!("transmissao-encerrada"),
    }
}

const fn repeats(sound: Sound) -> bool {
    matches!(sound, Sound::IncomingCall | Sound::Calling)
}

struct Output {
    sink: MixerDeviceSink,
    device: Option<String>,
    broken: Arc<AtomicBool>,
}

fn default_device() -> Option<String> {
    let device = rodio::cpal::default_host().default_output_device()?;
    Some(device.id().ok()?.to_string())
}

impl Output {
    fn open(device: Option<String>) -> Option<Self> {
        let broken = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&broken);
        let opened = DeviceSinkBuilder::from_default_device().and_then(|builder| {
            builder
                .with_error_callback(move |error| {
                    log::warn!("saída de áudio: {error}");
                    flag.store(true, Ordering::Relaxed);
                })
                .open_stream()
        });
        match opened {
            Ok(mut sink) => {
                sink.log_on_drop(false);
                Some(Self { sink, device, broken })
            }
            Err(error) => {
                log::warn!("não foi possível abrir a saída de áudio: {error}");
                None
            }
        }
    }
}

struct Voice {
    id: Arc<str>,
    player: rodio::Player,
    from_ms: u64,
}

#[derive(Default)]
pub struct Audio {
    output: RefCell<Option<Output>>,
    sounds: RefCell<HashMap<Sound, rodio::Player>>,
    voice: RefCell<Option<Voice>>,
}

impl Audio {
    pub fn new() -> Self {
        let audio = Self::default();
        // Abrir antes do primeiro som evita o atraso de iniciar o dispositivo.
        drop(audio.connect());
        audio
    }

    /// Um novo `Player` no dispositivo padrão atual, reabrindo a saída se ele mudou ou falhou.
    fn connect(&self) -> Option<rodio::Player> {
        let device = default_device();
        let mut output = self.output.borrow_mut();
        let stale =
            output.as_ref().is_none_or(|out| out.device != device || out.broken.load(Ordering::Relaxed));
        if stale {
            *output = Output::open(device);
        }
        output.as_ref().map(|out| rodio::Player::connect_new(out.sink.mixer()))
    }

    pub fn play_sound(&self, sound: Sound) {
        if repeats(sound) && self.sounds.borrow().contains_key(&sound) {
            return;
        }
        let source = match Decoder::new_wav(Cursor::new(wav(sound))) {
            Ok(source) => source,
            Err(error) => return log::warn!("som {sound:?} inválido: {error}"),
        };
        let Some(player) = self.connect() else { return };
        if repeats(sound) {
            player.append(source.buffered().repeat_infinite());
        } else {
            player.append(source);
        }
        if let Some(previous) = self.sounds.borrow_mut().insert(sound, player) {
            // Sons curtos repetidos se sobrepõem em vez de cortar o anterior.
            previous.detach();
        }
    }

    pub fn stop_sound(&self, sound: Sound) {
        let Some(player) = self.sounds.borrow_mut().remove(&sound) else { return };
        // Rampa de 25 ms fora da thread da interface, para o corte não estalar.
        let fade = std::thread::Builder::new().name("salve-som".into()).spawn(move || {
            for step in (0..5u8).rev() {
                player.set_volume(f32::from(step) / 5.0);
                std::thread::sleep(Duration::from_millis(5));
            }
            player.stop();
        });
        // Sem a thread o `Player` é descartado aqui mesmo, o que também para o som.
        if let Err(error) = fade {
            log::warn!("som parado sem a rampa: {error}");
        }
    }

    pub fn play_voice(&self, id: &str, mime: &str, bytes: Arc<[u8]>, from_ms: u64) {
        self.voice.borrow_mut().take();
        let Some(player) = self.connect() else { return };
        let mut from_ms = from_ms;
        if is_ogg_opus(&bytes) {
            match OpusSource::new(bytes, from_ms) {
                Ok(source) => player.append(source),
                Err(error) => return log::warn!("áudio {mime} inválido: {error}"),
            }
        } else {
            let length = bytes.len() as u64;
            let builder = Decoder::builder()
                .with_data(Cursor::new(bytes))
                .with_byte_len(length)
                .with_seekable(true)
                .with_mime_type(mime);
            match builder.build() {
                Ok(mut source) => {
                    if from_ms > 0 && source.try_seek(Duration::from_millis(from_ms)).is_err() {
                        from_ms = 0;
                    }
                    player.append(source);
                }
                Err(error) => return log::warn!("formato de áudio não suportado ({mime}): {error}"),
            }
        }
        *self.voice.borrow_mut() = Some(Voice { id: Arc::from(id), player, from_ms });
    }

    pub fn pause_voice(&self) {
        if let Some(voice) = &*self.voice.borrow() {
            voice.player.pause();
        }
    }

    pub fn voice_status(&self) -> Option<PlayerStatus> {
        self.voice.borrow().as_ref().map(|voice| {
            let ended = voice.player.empty();
            PlayerStatus {
                id: Arc::clone(&voice.id),
                playing: !voice.player.is_paused() && !ended,
                // Terminado volta ao início, para o próximo toque recomeçar.
                position_ms: if ended {
                    0
                } else {
                    voice.from_ms + voice.player.get_pos().as_millis() as u64
                },
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_embedded_sound_decodes() {
        for sound in [
            Sound::Message,
            Sound::IncomingCall,
            Sound::Calling,
            Sound::JoinRoom,
            Sound::LeaveRoom,
            Sound::MicrophoneOn,
            Sound::MicrophoneOff,
            Sound::ShareStarted,
            Sound::ShareEnded,
        ] {
            let samples = Decoder::new_wav(Cursor::new(wav(sound))).unwrap().count();
            assert!(samples > 9_000, "{sound:?}: {samples}");
        }
    }
}
