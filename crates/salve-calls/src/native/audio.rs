//! Microfone e alto-falante pelo WASAPI, com o cancelador de eco do libwebrtc entre os dois.
//!
//! O módulo de áudio do libwebrtc não é usado porque não permite volume por participante.

use super::{
    loopback,
    mixer::{BLOCK, Mixer},
};
use libwebrtc::{
    audio_frame::AudioFrame, audio_source::native::NativeAudioSource, native::apm::AudioProcessingModule,
};
use salve_api::{Failure, FailureKind, MediaDevice, MediaDeviceId};
use std::{
    borrow::Cow,
    collections::VecDeque,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::Duration,
};
use wasapi::{Device, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

pub(super) const RATE: u32 = 48_000;

pub(super) type SharedMixer = Arc<Mutex<Mixer>>;
pub(super) type SharedApm = Arc<Mutex<AudioProcessingModule>>;

/// Fio que roda até ser solto.
pub(super) struct Worker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub(super) fn spawn(name: &str, run: impl FnOnce(&AtomicBool) + Send + 'static) -> Result<Self, Failure> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || run(&flag))
            .map_err(|error| Failure::new(FailureKind::Unexpected, error.to_string()))?;
        Ok(Self { stop, thread: Some(thread) })
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("um fio de mídia terminou com pânico");
        }
    }
}

pub(super) fn new_apm() -> SharedApm {
    Arc::new(Mutex::new(AudioProcessingModule::new(true, true, true, true)))
}

fn failure(error: wasapi::WasapiError) -> Failure {
    let detail = error.to_string();
    let denied = detail.contains("0x80070005");
    let kind = if denied { FailureKind::MicrophoneDenied } else { FailureKind::DeviceNotFound };
    Failure::new(kind, detail)
}

fn enumerator() -> Result<DeviceEnumerator, Failure> {
    // Repetir a inicialização no mesmo fio é inofensivo.
    let _ = wasapi::initialize_mta();
    DeviceEnumerator::new().map_err(failure)
}

/// Aparelhos ativos de uma direção. Falha de um deles não esconde os outros.
pub(super) fn devices(direction: Direction) -> Result<Vec<MediaDevice>, Failure> {
    let collection = enumerator()?.get_device_collection(direction).map_err(failure)?;
    let count = collection.get_nbr_devices().map_err(failure)?;
    let devices = (0..count).filter_map(|index| {
        let device = collection.get_device_at_index(index).ok()?;
        Some(MediaDevice {
            id: MediaDeviceId::new(device.get_id().ok()?),
            name: device.get_friendlyname().ok()?.into(),
        })
    });
    Ok(devices.collect())
}

pub(super) fn default_device_id(direction: Direction) -> Option<String> {
    enumerator().ok()?.get_default_device(direction).ok()?.get_id().ok()
}

/// O aparelho escolhido ou, se ele sumiu, o padrão. O segundo valor indica a troca.
fn open(direction: Direction, wanted: Option<&MediaDeviceId>) -> Result<(Device, bool), Failure> {
    let enumerator = enumerator()?;
    if let Some(id) = wanted
        && let Ok(device) = enumerator.get_device(id.as_str())
        && device.get_state().is_ok_and(|state| state == wasapi::DeviceState::Active)
    {
        return Ok((device, false));
    }
    let device = enumerator.get_default_device(direction).map_err(failure)?;
    Ok((device, wanted.is_some()))
}

/// Abre o microfone em um fio e entrega blocos de 10 ms, já sem eco, a `source`.
///
/// Espera o aparelho abrir para devolver o motivo quando ele é negado. O segundo valor da resposta
/// é `true` quando o aparelho escolhido não existe mais e o padrão foi usado.
pub(super) fn microphone(
    wanted: Option<MediaDeviceId>,
    source: NativeAudioSource,
    apm: SharedApm,
    runtime: tokio::runtime::Handle,
    lost: impl FnOnce(Failure) + Send + 'static,
) -> Result<(Worker, bool), Failure> {
    let (ready, opened) = mpsc::channel();
    let worker = Worker::spawn("salve-mic", move |stop| {
        let result = capture(wanted.as_ref(), stop, &ready, |block| {
            if let Err(error) =
                apm.lock().unwrap_or_else(PoisonError::into_inner).process_stream(block, RATE as i32, 1)
            {
                log::warn!("processamento do microfone: {error}");
            }
            let frame = AudioFrame {
                data: Cow::Borrowed(block),
                sample_rate: RATE,
                num_channels: 1,
                samples_per_channel: RATE / 100,
            };
            if let Err(error) = runtime.block_on(source.capture_frame(&frame)) {
                log::warn!("envio do microfone: {error}");
            }
        });
        if let Err(error) = result {
            // Antes de abrir, o erro vai para quem está esperando; depois, para o motor.
            if ready.send(Err(error.clone())).is_err() {
                lost(error);
            }
        }
    })?;
    match opened.recv_timeout(Duration::from_secs(10)) {
        Ok(Ok(fallback)) => Ok((worker, fallback)),
        Ok(Err(error)) => Err(error),
        Err(_) => Err(Failure::new(FailureKind::DeviceNotFound, "o microfone não respondeu")),
    }
}

fn capture(
    wanted: Option<&MediaDeviceId>,
    stop: &AtomicBool,
    ready: &mpsc::Sender<Result<bool, Failure>>,
    mut sink: impl FnMut(&mut [i16]),
) -> Result<(), Failure> {
    let (device, fallback) = open(Direction::Capture, wanted)?;
    let mut client = device.get_iaudioclient().map_err(failure)?;
    let format = WaveFormat::new(16, 16, SampleType::Int, RATE as usize, 1, None);
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 };
    client.initialize_client(&format, Direction::Capture, mode, None).map_err(failure)?;
    let event = client.set_get_eventhandle().map_err(failure)?;
    let capture = client.get_audiocaptureclient().map_err(failure)?;
    client.start_stream().map_err(failure)?;
    // Quem pediu pode ter desistido; o fio para logo em seguida.
    let _ = ready.send(Ok(fallback));
    let mut bytes = VecDeque::new();
    let mut block = [0_i16; BLOCK / 2];
    while !stop.load(Ordering::Relaxed) {
        // Sem som não há pacotes; o tempo esgotado só serve para olhar o pedido de parada.
        let _ = event.wait_for_event(100);
        while capture.get_next_packet_size().map_err(failure)?.unwrap_or(0) > 0 {
            capture.read_from_device_to_deque(&mut bytes).map_err(failure)?;
        }
        while bytes.len() >= block.len() * 2 {
            for sample in &mut block {
                let low = bytes.pop_front().unwrap_or(0);
                *sample = i16::from_le_bytes([low, bytes.pop_front().unwrap_or(0)]);
            }
            sink(&mut block);
        }
    }
    client.stop_stream().map_err(failure)
}

/// Captura o som transmitido junto com a tela. Espera o loopback abrir para informar a falha.
pub(super) fn share_audio(
    target: loopback::Target,
    source: NativeAudioSource,
    runtime: tokio::runtime::Handle,
) -> Result<Worker, Failure> {
    let (ready, opened) = mpsc::channel();
    let worker = Worker::spawn("salve-loopback", move |stop| {
        let client = match loopback::Loopback::open(target) {
            Ok(client) => client,
            Err(error) => {
                let _ = ready.send(Err(error));
                return;
            }
        };
        let _ = ready.send(Ok(()));
        let result = client.run(stop, |block| {
            let frame = AudioFrame {
                data: Cow::Borrowed(block),
                sample_rate: RATE,
                num_channels: 2,
                samples_per_channel: RATE / 100,
            };
            if let Err(error) = runtime.block_on(source.capture_frame(&frame)) {
                log::warn!("envio do som da tela: {error}");
            }
        });
        if let Err(error) = result {
            log::warn!("{error}");
        }
    })?;
    match opened.recv_timeout(Duration::from_secs(5)) {
        Ok(result) => result.map(|()| worker),
        Err(_) => Err(Failure::new(FailureKind::CaptureDenied, "o loopback de áudio não respondeu")),
    }
}

/// Toca a mistura no aparelho de saída até ser solto. Sem aparelho, apenas descarta o áudio.
pub(super) fn speaker(
    wanted: Option<MediaDeviceId>,
    mixer: SharedMixer,
    apm: SharedApm,
    lost: impl FnOnce(Failure) + Send + 'static,
) -> Result<Worker, Failure> {
    Worker::spawn("salve-speaker", move |stop| {
        if let Err(error) = render(wanted.as_ref(), stop, &mixer, &apm) {
            lost(error);
        }
    })
}

fn render(
    wanted: Option<&MediaDeviceId>,
    stop: &AtomicBool,
    mixer: &SharedMixer,
    apm: &SharedApm,
) -> Result<(), Failure> {
    let (device, _) = open(Direction::Render, wanted)?;
    let mut client = device.get_iaudioclient().map_err(failure)?;
    let format = WaveFormat::new(16, 16, SampleType::Int, RATE as usize, 2, None);
    // 40 ms de buffer: folga contra falhas sem atraso perceptível.
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 400_000 };
    client.initialize_client(&format, Direction::Render, mode, None).map_err(failure)?;
    let event = client.set_get_eventhandle().map_err(failure)?;
    let render = client.get_audiorenderclient().map_err(failure)?;
    client.start_stream().map_err(failure)?;
    let mut mix = [0_i16; BLOCK];
    let mut bytes = [0_u8; BLOCK * 2];
    while !stop.load(Ordering::Relaxed) {
        while client.get_available_space_in_frames().map_err(failure)? as usize >= BLOCK / 2 {
            mixer.lock().unwrap_or_else(PoisonError::into_inner).mix(&mut mix);
            for (pair, sample) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(mix) {
                *pair = sample.to_le_bytes();
            }
            render.write_to_device(&bytes, None).map_err(failure)?;
            // O que vai tocar é a referência do cancelador de eco.
            if let Err(error) = apm.lock().unwrap_or_else(PoisonError::into_inner).process_reverse_stream(
                &mut mix,
                RATE as i32,
                2,
            ) {
                log::warn!("referência de eco: {error}");
            }
        }
        let _ = event.wait_for_event(100);
    }
    client.stop_stream().map_err(failure)
}
