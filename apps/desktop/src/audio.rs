//! Saída de áudio: sons do aplicativo e mensagens de voz recebidas.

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
use salve_api::{PlayerStatus, Sound};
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
        Sound::Deafened => embed!("ouvir-desligado"),
        Sound::Undeafened => embed!("ouvir-ligado"),
        Sound::Disconnected => embed!("conexao-caiu"),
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

/// O aparelho escolhido ou, se ele sumiu, o padrão do sistema. O ID é o do Windows, o mesmo que as
/// chamadas listam.
fn output_device(selected: Option<&str>) -> Option<cpal::Device> {
    let host = cpal::default_host();
    selected
        .and_then(|id| host.device_by_id(&cpal::DeviceId(cpal::HostId::Wasapi, id.to_owned())))
        .or_else(|| host.default_output_device())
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
                    log::warn!("saída de áudio: {error}");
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
                let id = id.unwrap_or_default();
                log::warn!("não foi possível abrir a saída de áudio {id}: {error}");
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
    /// Saída escolhida; `None` segue o padrão do sistema.
    selected: RefCell<Option<String>>,
    output: RefCell<Option<Output>>,
    sounds: RefCell<HashMap<Sound, rodio::Player>>,
    voice: RefCell<Option<Voice>>,
    speed: Arc<AtomicU32>,
    /// Volume do que toca. Só os testes o baixam.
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
        // Abrir antes do primeiro som evita o atraso de iniciar o dispositivo.
        audio.follow_device();
        audio
    }

    pub fn set_output_device(&self, device: Option<&str>) {
        *self.selected.borrow_mut() = device.map(str::to_owned);
        self.follow_device();
        // Se o padrão já estava aberto, nada reabre: sem isto a escolha perdida passaria calada.
        let current = self.output.borrow().as_ref().and_then(|out| out.device.clone());
        if device.is_some() && current.as_deref() != device {
            log::warn!("saída de áudio pedida: {device:?}; em uso: {current:?}");
        }
    }

    pub fn set_speed(&self, speed: f32) {
        self.speed.store(speed.clamp(0.5, 3.0).to_bits(), Ordering::Relaxed);
    }

    /// Reabre a saída se o aparelho em uso mudou ou falhou, levando junto o que estava tocando.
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
            log::warn!("a saída de áudio escolhida não está disponível; usando a padrão");
        }
        let Some(device) = device else {
            log::warn!("nenhuma saída de áudio");
            return self.output.borrow_mut().take().map_or((), drop);
        };
        let before = self.output.replace(Output::open(device));
        if before.is_none() {
            return;
        }
        // Os toques em repetição continuam; os sons curtos já teriam acabado.
        let ringing: Vec<Sound> = self.sounds.borrow().keys().copied().filter(|&s| repeats(s)).collect();
        self.sounds.borrow_mut().clear();
        for sound in ringing {
            self.play_sound(sound);
        }
        let voice = self.voice.borrow_mut().take();
        if let Some(voice) = voice
            && !voice.player.empty()
        {
            let (paused, from) = (voice.player.is_paused(), voice.position_ms());
            self.play_voice(&voice.id, &voice.mime, voice.bytes, from);
            if paused {
                self.pause_voice();
            }
        }
    }

    /// Um novo `Player` na saída atual.
    fn connect(&self) -> Option<rodio::Player> {
        self.follow_device();
        let output = self.output.borrow();
        let player = rodio::Player::connect_new(output.as_ref()?.sink.mixer());
        player.set_volume(self.volume.get());
        Some(player)
    }

    pub fn play_sound(&self, sound: Sound) {
        if repeats(sound) && self.sounds.borrow().contains_key(&sound) {
            return;
        }
        let source = match Decoder::new_wav(Cursor::new(wav(sound))) {
            Ok(source) => source,
            Err(error) => return log::warn!("som {sound:?} inválido: {error}"),
        };
        let Some(player) = self.connect() else {
            return log::warn!("o som {sound:?} não saiu: sem saída de áudio");
        };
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
        let Some(player) = self.connect() else {
            return log::warn!("o áudio não tocou: sem saída de áudio");
        };
        let mut from_ms = from_ms;
        let pace = Arc::new(Pace::new(Arc::clone(&self.speed)));
        if is_ogg_opus(&bytes) {
            match OpusSource::new(Arc::clone(&bytes), from_ms) {
                Ok(source) => player.append(Stretch::new(source, Arc::clone(&pace))),
                Err(error) => return log::warn!("áudio {mime} inválido: {error}"),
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
                Err(error) => return log::warn!("formato de áudio não suportado ({mime}): {error}"),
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

    pub fn voice_status(&self) -> Option<PlayerStatus> {
        self.voice.borrow().as_ref().map(|voice| {
            let ended = voice.player.empty();
            PlayerStatus {
                id: Arc::clone(&voice.id),
                playing: !voice.player.is_paused() && !ended,
                // Terminado volta ao início, para o próximo toque recomeçar.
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
            Sound::Deafened,
            Sound::Undeafened,
            Sound::Disconnected,
        ] {
            let samples = Decoder::new_wav(Cursor::new(wav(sound))).unwrap().count();
            assert!(samples > 9_000, "{sound:?}: {samples}");
        }
    }

    /// Usa a saída real, com volume zero: nada se ouve.
    #[test]
    #[ignore = "precisa de uma saída de áudio"]
    fn voice_keeps_its_position_across_speed_and_device() {
        let audio = Audio::new();
        audio.volume.set(0.0);
        let mut encoder = crate::opus::VoiceEncoder::new().unwrap();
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
        // Uma saída que não existe cai na padrão e não perde o ponto.
        audio.set_output_device(Some("nenhum"));
        audio.set_output_device(None);
        audio.pause_voice();
        assert!(position() >= normal + fast - 100);
        assert!(!audio.voice_status().unwrap().playing);
        audio.play_sound(Sound::Deafened);
        audio.play_sound(Sound::Calling);
        audio.stop_sound(Sound::Calling);
    }
}
