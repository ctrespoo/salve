//! Gravação de voz do microfone para Ogg/Opus.

use crate::opus::{OpusError, SAMPLE_RATE, VoiceEncoder};
use futures_channel::oneshot;
use rodio::cpal::{
    self, FromSample, Sample as _, SampleFormat, SizedSample,
    traits::{DeviceTrait as _, HostTrait as _, StreamTrait as _},
};
use salve_api::{Failure, FailureKind, LocalFuture, Recorder, Recording, Upload};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

const WAVEFORM_BARS: usize = 100;
/// Trinta minutos: depois disso o que chega é descartado.
const MAX_SAMPLES: u64 = SAMPLE_RATE as u64 * 60 * 30;

#[derive(Default)]
struct Meter {
    /// Amplitude atual como bits de `f32`.
    level: AtomicU32,
    elapsed_ms: AtomicU64,
    paused: AtomicBool,
}

/// O que chega à thread do codificador, na ordem.
enum Input {
    Block(Vec<f32>),
    Preview(oneshot::Sender<Result<Encoded, OpusError>>),
}

/// Reamostra o que o dispositivo entrega para 48 kHz, por interpolação linear.
struct Resampler {
    step: f64,
    position: f64,
    previous: f32,
}

impl Resampler {
    fn new(from: u32) -> Self {
        Self { step: f64::from(from) / f64::from(SAMPLE_RATE), position: 0.0, previous: 0.0 }
    }

    /// `position` é relativa à amostra anterior ao bloco atual.
    fn push(&mut self, input: &[f32], output: &mut Vec<f32>) {
        output.clear();
        if input.is_empty() {
            return;
        }
        while self.position < input.len() as f64 {
            let index = self.position as usize;
            let before = if index == 0 { self.previous } else { input[index - 1] };
            let fraction = (self.position - index as f64) as f32;
            output.push(before + (input[index] - before) * fraction);
            self.position += self.step;
        }
        self.position -= input.len() as f64;
        self.previous = input[input.len() - 1];
    }
}

/// A gravação pronta para enviar, quando o codificador responder.
async fn recording(encoded: oneshot::Receiver<Result<Encoded, OpusError>>) -> Result<Recording, Failure> {
    let encoded = encoded
        .await
        .map_err(|_| Failure::new(FailureKind::Unexpected, "o codificador de voz parou"))?
        .map_err(|error| Failure::new(FailureKind::Unexpected, error.to_string()))?;
    if encoded.samples == 0 {
        return Err(Failure::new(FailureKind::DeviceNotFound, "o microfone não entregou áudio"));
    }
    Ok(Recording {
        audio: Upload {
            file_name: "mensagem-de-voz.ogg".into(),
            mime: "audio/ogg".into(),
            bytes: encoded.bytes.into(),
        },
        duration_ms: encoded.samples / u64::from(SAMPLE_RATE / 1_000),
        waveform: waveform(&encoded.peaks).into(),
    })
}

/// Resume os picos de cada quadro em no máximo 100 barras de 0 a 255.
fn waveform(peaks: &[f32]) -> Vec<u8> {
    let bars = peaks.len().min(WAVEFORM_BARS);
    (0..bars)
        .map(|bar| {
            let slice = &peaks[bar * peaks.len() / bars..(bar + 1) * peaks.len() / bars];
            let peak = slice.iter().copied().fold(0.0, f32::max);
            (peak.clamp(0.0, 1.0) * 255.0).round() as u8
        })
        .collect()
}

struct Encoded {
    bytes: Vec<u8>,
    samples: u64,
    peaks: Vec<f32>,
}

fn encode(inputs: mpsc::Receiver<Input>, rate: u32, meter: &Meter) -> Result<Encoded, OpusError> {
    let mut encoder = VoiceEncoder::new()?;
    let mut resampler = Resampler::new(rate);
    let (mut resampled, mut peaks) = (Vec::new(), Vec::new());
    let mut samples = 0u64;
    let (mut peak, mut in_frame) = (0.0f32, 0usize);
    for input in inputs {
        let block = match input {
            Input::Block(block) => block,
            Input::Preview(reply) => {
                let mut heard = peaks.clone();
                if in_frame > 0 {
                    heard.push(peak);
                }
                let preview = encoder.preview().map(|bytes| Encoded { bytes, samples, peaks: heard });
                // Quem pediu pode ter desistido de ouvir.
                let _ = reply.send(preview);
                continue;
            }
        };
        resampler.push(&block, &mut resampled);
        if samples >= MAX_SAMPLES {
            continue;
        }
        for sample in &resampled {
            peak = peak.max(sample.abs());
            in_frame += 1;
            if in_frame == crate::opus::FRAME {
                peaks.push(peak);
                (peak, in_frame) = (0.0, 0);
            }
        }
        samples += resampled.len() as u64;
        meter.elapsed_ms.store(samples / u64::from(SAMPLE_RATE / 1_000), Ordering::Relaxed);
        encoder.push(&resampled)?;
    }
    if in_frame > 0 {
        peaks.push(peak);
    }
    Ok(Encoded { bytes: encoder.finish()?, samples, peaks })
}

/// Entrega ao codificador o bloco em mono e atualiza o medidor.
fn capture<T: SizedSample>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    blocks: mpsc::Sender<Input>,
    meter: Arc<Meter>,
) -> Result<cpal::Stream, cpal::BuildStreamError>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels.max(1));
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            // Uma pausa ainda pode entregar o que estava no buffer do aparelho.
            if meter.paused.load(Ordering::Relaxed) {
                return;
            }
            let mono: Vec<f32> = data
                .chunks_exact(channels)
                .map(|frame| frame.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / channels as f32)
                .collect();
            let peak = mono.iter().fold(0.0f32, |peak, s| peak.max(s.abs())).min(1.0);
            meter.level.store(peak.to_bits(), Ordering::Relaxed);
            // O receptor só some quando a gravação termina.
            let _ = blocks.send(Input::Block(mono));
        },
        |error| log::warn!("microfone: {error}"),
        None,
    )
}

fn device_failure(detail: impl std::fmt::Display) -> Failure {
    let detail = detail.to_string();
    // O Windows responde "acesso negado" quando o microfone está bloqueado na privacidade.
    let denied = detail.contains("0x80070005") || detail.to_lowercase().contains("denied");
    let kind = if denied { FailureKind::MicrophoneDenied } else { FailureKind::DeviceNotFound };
    Failure::new(kind, detail)
}

pub struct MicRecorder {
    stream: cpal::Stream,
    meter: Arc<Meter>,
    inputs: mpsc::Sender<Input>,
    encoded: oneshot::Receiver<Result<Encoded, OpusError>>,
}

impl MicRecorder {
    pub fn start() -> Result<Self, Failure> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or_else(|| Failure::new(FailureKind::DeviceNotFound, "nenhum microfone"))?;
        let supported = device.default_input_config().map_err(device_failure)?;
        let config = supported.config();
        let meter = Arc::new(Meter::default());
        let (blocks, received) = mpsc::channel();
        let (done, encoded) = oneshot::channel();
        let rate = config.sample_rate;
        let worker = Arc::clone(&meter);
        thread::Builder::new()
            .name("salve-voz".into())
            .spawn(move || {
                // Ninguém espera o resultado de uma gravação cancelada.
                let _ = done.send(encode(received, rate, &worker));
            })
            .map_err(|error| Failure::new(FailureKind::Unexpected, error.to_string()))?;
        let meter_in = Arc::clone(&meter);
        let inputs = blocks.clone();
        let stream = match supported.sample_format() {
            SampleFormat::F32 => capture::<f32>(&device, &config, blocks, meter_in),
            SampleFormat::I16 => capture::<i16>(&device, &config, blocks, meter_in),
            SampleFormat::I32 => capture::<i32>(&device, &config, blocks, meter_in),
            SampleFormat::U16 => capture::<u16>(&device, &config, blocks, meter_in),
            other => {
                return Err(Failure::new(
                    FailureKind::DeviceNotFound,
                    format!("formato {other} não suportado"),
                ));
            }
        }
        .map_err(device_failure)?;
        stream.play().map_err(device_failure)?;
        Ok(Self { stream, meter, inputs, encoded })
    }
}

impl Recorder for MicRecorder {
    fn level(&self) -> f32 {
        f32::from_bits(self.meter.level.load(Ordering::Relaxed))
    }

    fn elapsed_ms(&self) -> u64 {
        self.meter.elapsed_ms.load(Ordering::Relaxed)
    }

    fn paused(&self) -> bool {
        self.meter.paused.load(Ordering::Relaxed)
    }

    fn pause(&self) {
        self.meter.paused.store(true, Ordering::Relaxed);
        self.meter.level.store(0, Ordering::Relaxed);
        // Parar o aparelho apaga o aviso de microfone em uso do Windows.
        if let Err(error) = self.stream.pause() {
            log::warn!("o microfone não pausou: {error}");
        }
    }

    fn resume(&self) {
        match self.stream.play() {
            Ok(()) => self.meter.paused.store(false, Ordering::Relaxed),
            Err(error) => log::warn!("a gravação não continuou: {error}"),
        }
    }

    fn preview(&self) -> LocalFuture<Result<Recording, Failure>> {
        let (reply, preview) = oneshot::channel();
        // Sem o codificador a resposta é descartada e a espera falha.
        let _ = self.inputs.send(Input::Preview(reply));
        Box::pin(recording(preview))
    }

    fn finish(self: Box<Self>) -> LocalFuture<Result<Recording, Failure>> {
        let Self { stream, inputs, encoded, .. } = *self;
        // Fechar a captura e este remetente encerra o canal, e o codificador termina o arquivo.
        drop((stream, inputs));
        Box::pin(recording(encoded))
    }

    fn cancel(self: Box<Self>) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_to_48_khz_across_blocks() {
        let mut resampler = Resampler::new(44_100);
        let mut output = Vec::new();
        let total: usize = std::iter::repeat_n([0.25f32; 441], 100)
            .map(|block| {
                resampler.push(&block, &mut output);
                output.len()
            })
            .sum();
        assert!((47_999..=48_001).contains(&total), "{total}");
        assert_eq!(output.last(), Some(&0.25));
    }

    #[test]
    fn preview_does_not_end_the_recording() {
        let meter = Meter::default();
        let (blocks, inputs) = mpsc::channel();
        let (reply, preview) = oneshot::channel();
        for input in [Input::Block(vec![0.2; 48_000]), Input::Preview(reply), Input::Block(vec![0.2; 48_000])]
        {
            blocks.send(input).unwrap();
        }
        drop(blocks);
        let whole = encode(inputs, 48_000, &meter).unwrap();
        let so_far = futures_util::FutureExt::now_or_never(preview).unwrap().unwrap().unwrap();
        assert_eq!((so_far.samples, whole.samples), (48_000, 96_000));
        assert!(crate::opus::is_ogg_opus(&so_far.bytes));
        assert!(so_far.bytes.len() < whole.bytes.len());
        let heard = crate::opus::OpusSource::new(so_far.bytes.into(), 0).unwrap().count();
        assert!((47_000..=48_000).contains(&heard), "{heard}");
    }

    #[test]
    fn waveform_is_bounded() {
        assert_eq!(waveform(&[]), Vec::<u8>::new());
        assert_eq!(waveform(&[0.0, 0.5, 2.0]), [0, 128, 255]);
        assert_eq!(waveform(&vec![1.0; 12_345]).len(), 100);
    }
}
