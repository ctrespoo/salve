//! Voz em Ogg/Opus (RFC 7845), o formato das mensagens de voz do Matrix.

use ogg::{PacketReader, PacketWriteEndInfo, PacketWriter};
use rodio::{ChannelCount, SampleRate, Source};
use std::{io::Cursor, num::NonZero, ptr::NonNull, sync::Arc, time::Duration};

pub const SAMPLE_RATE: u32 = 48_000;
/// 20 ms a 48 kHz.
pub const FRAME: usize = 960;
/// Maior quadro que o Opus produz: 120 ms.
const MAX_FRAME: usize = 5_760;
const SERIAL: u32 = 0x5341_4c56;

#[derive(Debug, thiserror::Error)]
pub enum OpusError {
    #[error("libopus: código {0}")]
    Codec(i32),
    #[error("Ogg inválido: {0}")]
    Ogg(#[from] ogg::OggReadError),
    #[error("falha ao escrever Ogg: {0}")]
    Write(#[from] std::io::Error),
    #[error("cabeçalho Opus ausente ou não suportado")]
    Header,
}

/// Codificador de voz mono que escreve um arquivo Ogg em memória.
pub struct VoiceEncoder {
    encoder: NonNull<unsafe_libopus::OpusEncoder>,
    pending: Vec<f32>,
    /// Quadros prontos. O arquivo é montado na hora, para uma prévia não encerrar a gravação.
    packets: Vec<Box<[u8]>>,
    lookahead: u64,
    samples: u64,
}

impl VoiceEncoder {
    pub fn new() -> Result<Self, OpusError> {
        let mut error = 0;
        // SAFETY: os parâmetros são constantes válidas e `error` vive durante a chamada.
        let raw = unsafe {
            unsafe_libopus::opus_encoder_create(
                SAMPLE_RATE as i32,
                1,
                unsafe_libopus::OPUS_APPLICATION_VOIP,
                &mut error,
            )
        };
        let encoder = NonNull::new(raw).ok_or(OpusError::Codec(error))?;
        let mut lookahead = 0i32;
        // SAFETY: `encoder` acabou de ser criado e cada pedido recebe o tipo que documenta.
        unsafe {
            unsafe_libopus::opus_encoder_ctl_impl(
                encoder.as_ptr(),
                unsafe_libopus::OPUS_SET_BITRATE_REQUEST,
                unsafe_libopus::varargs!(32_000),
            );
            unsafe_libopus::opus_encoder_ctl_impl(
                encoder.as_ptr(),
                unsafe_libopus::OPUS_GET_LOOKAHEAD_REQUEST,
                unsafe_libopus::varargs!(&mut lookahead),
            );
        }
        Ok(Self {
            encoder,
            pending: Vec::with_capacity(FRAME * 2),
            packets: Vec::new(),
            lookahead: u64::try_from(lookahead).unwrap_or(0),
            samples: 0,
        })
    }

    fn write_headers(&self, ogg: &mut PacketWriter<'_, Vec<u8>>) -> Result<(), OpusError> {
        let mut head = b"OpusHead\x01\x01".to_vec();
        head.extend_from_slice(&u16::try_from(self.lookahead).unwrap_or(0).to_le_bytes());
        head.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
        head.extend_from_slice(&[0, 0, 0]);
        ogg.write_packet(head, SERIAL, PacketWriteEndInfo::EndPage, 0)?;
        let mut tags = b"OpusTags".to_vec();
        tags.extend_from_slice(&5u32.to_le_bytes());
        tags.extend_from_slice(b"Salve");
        tags.extend_from_slice(&0u32.to_le_bytes());
        ogg.write_packet(tags, SERIAL, PacketWriteEndInfo::EndPage, 0)?;
        Ok(())
    }

    /// Amostras mono a 48 kHz.
    pub fn push(&mut self, samples: &[f32]) -> Result<(), OpusError> {
        self.samples += samples.len() as u64;
        self.pending.extend_from_slice(samples);
        let mut start = 0;
        while self.pending.len() - start >= FRAME {
            self.encode(start)?;
            start += FRAME;
        }
        self.pending.drain(..start);
        Ok(())
    }

    fn encode(&mut self, start: usize) -> Result<(), OpusError> {
        let mut packet = vec![0u8; 1_500];
        let pcm = &self.pending[start..start + FRAME];
        // SAFETY: `pcm` tem FRAME amostras mono e `packet` tem o tamanho informado.
        let length = unsafe {
            unsafe_libopus::opus_encode_float(
                self.encoder.as_ptr(),
                pcm.as_ptr(),
                FRAME as i32,
                packet.as_mut_ptr(),
                packet.len() as i32,
            )
        };
        packet.truncate(usize::try_from(length).map_err(|_| OpusError::Codec(length))?);
        self.packets.push(packet.into_boxed_slice());
        Ok(())
    }

    fn encoded(&self) -> u64 {
        self.packets.len() as u64 * FRAME as u64
    }

    /// O arquivo com os quadros prontos, terminando na amostra `end`.
    fn file(&self, end: u64) -> Result<Vec<u8>, OpusError> {
        let mut ogg = PacketWriter::new(Vec::new());
        self.write_headers(&mut ogg)?;
        for (index, packet) in self.packets.iter().enumerate() {
            let (info, granule) = if index + 1 == self.packets.len() {
                (PacketWriteEndInfo::EndStream, end)
            } else {
                (PacketWriteEndInfo::NormalPacket, (index as u64 + 1) * FRAME as u64)
            };
            ogg.write_packet(&packet[..], SERIAL, info, granule)?;
        }
        Ok(std::mem::take(ogg.inner_mut()))
    }

    /// O que já foi codificado, sem encerrar.
    pub fn preview(&self) -> Result<Vec<u8>, OpusError> {
        self.file(self.encoded())
    }

    /// Completa o último quadro e devolve o arquivo.
    pub fn finish(mut self) -> Result<Vec<u8>, OpusError> {
        let end = self.samples + self.lookahead;
        // Silêncio suficiente para escoar o atraso do codificador.
        while self.encoded() < end {
            self.pending.resize(FRAME, 0.0);
            self.encode(0)?;
            self.pending.clear();
        }
        self.file(end)
    }
}

impl Drop for VoiceEncoder {
    fn drop(&mut self) {
        // SAFETY: o ponteiro veio de `opus_encoder_create` e é liberado só aqui.
        unsafe { unsafe_libopus::opus_encoder_destroy(self.encoder.as_ptr()) }
    }
}

pub fn is_ogg_opus(bytes: &[u8]) -> bool {
    bytes.starts_with(b"OggS") && bytes.get(..256).unwrap_or(bytes).windows(8).any(|w| w == b"OpusHead")
}

/// Decodifica sob demanda, para não guardar o áudio inteiro aberto.
pub struct OpusSource {
    packets: PacketReader<Cursor<Arc<[u8]>>>,
    decoder: NonNull<unsafe_libopus::OpusDecoder>,
    channels: u16,
    buffer: Vec<f32>,
    position: usize,
    /// Amostras intercaladas ainda a descartar (pre-skip e busca).
    skip: u64,
}

// SAFETY: o decodificador é um estado próprio, sem referências compartilhadas, usado por um dono só.
unsafe impl Send for OpusSource {}

impl OpusSource {
    pub fn new(bytes: Arc<[u8]>, from_ms: u64) -> Result<Self, OpusError> {
        let mut packets = PacketReader::new(Cursor::new(bytes));
        let head = packets.read_packet_expected()?.data;
        let (channels, pre_skip) = match head.get(..12) {
            Some(start) if start.starts_with(b"OpusHead") && matches!(start[9], 1 | 2) => {
                (u16::from(start[9]), u64::from(u16::from_le_bytes([start[10], start[11]])))
            }
            _ => return Err(OpusError::Header),
        };
        packets.read_packet_expected()?;
        let mut error = 0;
        // SAFETY: taxa e canais válidos, `error` vive durante a chamada.
        let raw = unsafe {
            unsafe_libopus::opus_decoder_create(SAMPLE_RATE as i32, i32::from(channels), &mut error)
        };
        let decoder = NonNull::new(raw).ok_or(OpusError::Codec(error))?;
        let skip = (pre_skip + from_ms.saturating_mul(u64::from(SAMPLE_RATE) / 1_000)) * u64::from(channels);
        Ok(Self { packets, decoder, channels, buffer: Vec::new(), position: 0, skip })
    }

    fn refill(&mut self) -> Option<()> {
        loop {
            let packet = self.packets.read_packet().ok()??;
            self.buffer.resize(MAX_FRAME * usize::from(self.channels), 0.0);
            // SAFETY: `buffer` comporta MAX_FRAME amostras por canal e o pacote informa seu tamanho.
            let decoded = unsafe {
                unsafe_libopus::opus_decode_float(
                    self.decoder.as_ptr(),
                    packet.data.as_ptr(),
                    i32::try_from(packet.data.len()).ok()?,
                    self.buffer.as_mut_ptr(),
                    MAX_FRAME as i32,
                    0,
                )
            };
            // Um pacote corrompido é pulado.
            let Ok(decoded) = usize::try_from(decoded) else { continue };
            self.buffer.truncate(decoded * usize::from(self.channels));
            let skipped = self.skip.min(self.buffer.len() as u64);
            self.skip -= skipped;
            self.position = skipped as usize;
            if self.position < self.buffer.len() {
                return Some(());
            }
        }
    }
}

impl Iterator for OpusSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.position >= self.buffer.len() {
            self.refill()?;
        }
        let sample = self.buffer.get(self.position).copied();
        self.position += 1;
        sample
    }
}

impl Source for OpusSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        NonZero::new(self.channels).unwrap_or(NonZero::<u16>::MIN)
    }

    fn sample_rate(&self) -> SampleRate {
        NonZero::new(SAMPLE_RATE).unwrap_or(NonZero::<u32>::MIN)
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

impl Drop for OpusSource {
    fn drop(&mut self) {
        // SAFETY: o ponteiro veio de `opus_decoder_create` e é liberado só aqui.
        unsafe { unsafe_libopus::opus_decoder_destroy(self.decoder.as_ptr()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(samples: usize) -> Vec<f32> {
        (0..samples).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5).collect()
    }

    #[test]
    fn round_trips_a_tone_with_exact_length_and_seek() {
        let mut encoder = VoiceEncoder::new().unwrap();
        // Blocos de tamanho estranho, como os do microfone.
        for block in tone(48_000 + 123).chunks(441) {
            encoder.push(block).unwrap();
        }
        let file: Arc<[u8]> = encoder.finish().unwrap().into();
        assert!(is_ogg_opus(&file));
        assert!(file.len() < 10_000, "{} bytes", file.len());

        let decoded: Vec<f32> = OpusSource::new(Arc::clone(&file), 0).unwrap().collect();
        // O fim pode sobrar até um quadro: o corte pelo granule não é aplicado na reprodução.
        assert!((48_123..48_123 + FRAME * 2).contains(&decoded.len()), "{}", decoded.len());
        let rms = (decoded[4_800..43_200].iter().map(|s| s * s).sum::<f32>() / 38_400.0).sqrt();
        assert!((0.25..0.45).contains(&rms), "rms {rms}");
        let rest = OpusSource::new(file, 500).unwrap().count();
        assert_eq!(rest, decoded.len() - 24_000);
    }

    #[test]
    fn rejects_what_is_not_opus() {
        assert!(!is_ogg_opus(b"OggS vorbis"));
        assert!(OpusSource::new(Arc::from(&b"RIFF"[..]), 0).is_err());
    }
}
