//! Ogg/Opus voice messages for Matrix (RFC 7845).

use ogg::{PacketReader, PacketWriteEndInfo, PacketWriter};
use rodio::{ChannelCount, SampleRate, Source};
use std::{io::Cursor, num::NonZero, ptr::NonNull, sync::Arc, time::Duration};

pub const SAMPLE_RATE: u32 = 48_000;
/// 20 ms at 48 kHz.
pub const FRAME: usize = 960;
/// Maximum Opus frame duration of 120 ms.
const MAX_FRAME: usize = 5_760;
const SERIAL: u32 = 0x5341_4c56;

#[derive(Debug, thiserror::Error)]
pub enum OpusError {
    #[error("libopus error code {0}")]
    Codec(i32),
    #[error("invalid Ogg: {0}")]
    Ogg(#[from] ogg::OggReadError),
    #[error("could not write Ogg: {0}")]
    Write(#[from] std::io::Error),
    #[error("missing or unsupported Opus header")]
    Header,
}

/// Mono speech encoder that writes Ogg to memory.
pub struct VoiceEncoder {
    encoder: NonNull<unsafe_libopus::OpusEncoder>,
    denoiser: Option<salve_calls::VoiceDenoiser>,
    pending: Vec<f32>,
    /// Completed frames. Build the file on demand to allow previews without ending the recording.
    packets: Vec<Box<[u8]>>,
    lookahead: u64,
    samples: u64,
}

impl VoiceEncoder {
    pub fn new(suppress_noise: bool) -> Result<Self, OpusError> {
        let mut error = 0;
        // SAFETY: The parameters are valid constants and `error` lives through the call.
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
        // SAFETY: The encoder was just created and each control request receives its documented argument
        // type.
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
            denoiser: suppress_noise.then(salve_calls::VoiceDenoiser::default),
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

    /// Mono samples at 48 kHz.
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
        let pcm = &mut self.pending[start..start + FRAME];
        if let Some(denoiser) = &mut self.denoiser {
            // One 20 ms Opus frame consists of two 10 ms WebRTC blocks.
            for samples in pcm.as_chunks_mut::<480>().0 {
                denoiser.process(samples);
            }
        }
        // SAFETY: `pcm` holds FRAME mono samples and `packet` has the specified capacity.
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

    /// Build the file from encoded frames up to sample `end`.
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

    /// Preview the encoded frames so far without finalizing.
    pub fn preview(&self) -> Result<Vec<u8>, OpusError> {
        self.file(self.encoded())
    }

    /// Complete the last frame and return the finished file.
    pub fn finish(mut self) -> Result<Vec<u8>, OpusError> {
        let end = self.samples + self.lookahead;
        // Add enough silence to flush the encoder delay.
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
        // SAFETY: This pointer came from `opus_encoder_create` and is released only here.
        unsafe { unsafe_libopus::opus_encoder_destroy(self.encoder.as_ptr()) }
    }
}

pub fn is_ogg_opus(bytes: &[u8]) -> bool {
    bytes.starts_with(b"OggS") && bytes.get(..256).unwrap_or(bytes).windows(8).any(|w| w == b"OpusHead")
}

/// Decode on demand to avoid retaining the entire uncompressed recording.
pub struct OpusSource {
    packets: PacketReader<Cursor<Arc<[u8]>>>,
    decoder: NonNull<unsafe_libopus::OpusDecoder>,
    channels: u16,
    buffer: Vec<f32>,
    position: usize,
    /// Interleaved samples still to discard for pre-skip and seeking.
    skip: u64,
}

// SAFETY: The decoder owns independent state without shared references and has a single owner.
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
        // SAFETY: The sample rate and channel count are valid. `error` lives through the call.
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
            // SAFETY: `buffer` holds MAX_FRAME samples per channel and the packet supplies its length.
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
            // Skip damaged packets.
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
        // SAFETY: This pointer came from `opus_decoder_create` and is released only here.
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
        let mut encoder = VoiceEncoder::new(false).unwrap();
        // Uneven buffer sizes like those delivered by microphones.
        for block in tone(48_000 + 123).chunks(441) {
            encoder.push(block).unwrap();
        }
        let file: Arc<[u8]> = encoder.finish().unwrap().into();
        assert!(is_ogg_opus(&file));
        assert!(file.len() < 10_000, "{} bytes", file.len());

        let decoded: Vec<f32> = OpusSource::new(Arc::clone(&file), 0).unwrap().collect();
        // Playback may include up to one extra frame at the end because the granule position is not
        // applied.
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
