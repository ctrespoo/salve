//! WebRTC processes 10 ms frames. The echo reference must be the exact mix sent to the device,
//! after per-person volume changes and deafen. Never filter program audio or the speaker output.

use super::{audio::RATE, mixer::BLOCK};
use libwebrtc::{RtcError, native::apm::AudioProcessingModule};
use salve_api::MicrophoneProcessing;
use std::sync::{Arc, Mutex, PoisonError};

const MONO: usize = BLOCK / 2;
const SAMPLES_PER_MS: u32 = RATE / 1000;

pub(super) type SharedApm = Arc<Mutex<Processor>>;

pub(super) struct Processor {
    options: MicrophoneProcessing,
    module: AudioProcessingModule,
    playback_ms: i32,
}

impl Processor {
    fn new(options: MicrophoneProcessing) -> Self {
        let module = AudioProcessingModule::new(
            options.echo_cancellation,
            true, // automatic gain control
            true, // high-pass filter
            options.noise_suppression,
        );
        Self { module, options, playback_ms: 0 }
    }

    pub(super) fn shared(options: MicrophoneProcessing) -> SharedApm {
        Arc::new(Mutex::new(Self::new(options)))
    }

    pub(super) fn options(apm: &SharedApm) -> MicrophoneProcessing {
        apm.lock().unwrap_or_else(PoisonError::into_inner).options
    }

    /// Only the actor changes settings. Construct and destroy the module outside the audio lock.
    pub(super) fn configure(apm: &SharedApm, options: MicrophoneProcessing) {
        if Self::options(apm) != options {
            let next = Self::new(options);
            let previous = {
                let mut active = apm.lock().unwrap_or_else(PoisonError::into_inner);
                std::mem::replace(&mut *active, next)
            };
            drop(previous);
        }
    }

    pub(super) fn playback(&mut self, mix: &mut [i16; BLOCK], queued: u32) -> Result<(), RtcError> {
        if self.options.echo_cancellation {
            self.playback_ms = (queued / SAMPLES_PER_MS).min(500) as i32;
            self.module.process_reverse_stream(mix, RATE as i32, 2)?;
        }
        Ok(())
    }

    pub(super) fn capture(&mut self, block: &mut [i16; MONO], capture_ms: i32) -> Result<(), RtcError> {
        if self.options.echo_cancellation {
            // The delay seen by AEC is the time from reference to playback plus capture to processing.
            self.module.set_stream_delay_ms((self.playback_ms + capture_ms).clamp(0, 500))?;
        }
        self.module.process_stream(block, RATE as i32, 1)
    }
}

/// A voice note has no call playback reference. Suppress background noise independently
/// without mixing in another application or requesting loopback capture.
pub struct VoiceDenoiser(AudioProcessingModule);

impl Default for VoiceDenoiser {
    fn default() -> Self {
        Self(AudioProcessingModule::new(false, false, true, true))
    }
}

impl VoiceDenoiser {
    /// Filter 10 ms of mono 48 kHz PCM before Opus encoding. Leave the input intact on failure.
    pub fn process(&mut self, samples: &mut [f32; MONO]) {
        let mut block = [0i16; MONO];
        for (target, sample) in block.iter_mut().zip(samples.iter()) {
            *target = (*sample * 32768.) as i16;
        }
        if let Err(error) = self.0.process_stream(&mut block, RATE as i32, 1) {
            log::warn!(error:? = error; "Voice message noise suppression failed");
            return;
        }
        for (target, sample) in samples.iter_mut().zip(block) {
            *target = f32::from(sample) / 32768.;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: &mut u32) -> i16 {
        *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (*seed >> 16) as i16 / 6
    }

    fn energy(samples: &[i16]) -> f64 {
        samples.iter().map(|s| f64::from(*s).powi(2)).sum()
    }

    #[test]
    fn filters_can_change_live_on_the_same_input_and_output() {
        let apm = Processor::shared(MicrophoneProcessing::default());
        let speaker = Arc::clone(&apm);
        for echo_cancellation in [true, false] {
            for noise_suppression in [true, false] {
                let changed = MicrophoneProcessing { echo_cancellation, noise_suppression };
                Processor::configure(&apm, changed);
                assert_eq!(Processor::options(&speaker), changed);
                speaker.lock().unwrap().playback(&mut [0; BLOCK], 1440).unwrap();
                let mut input = apm.lock().unwrap();
                assert_eq!(input.playback_ms, if echo_cancellation { 30 } else { 0 });
                input.capture(&mut [0; MONO], 10).unwrap();
            }
        }
    }

    #[test]
    fn voice_notes_attenuate_steady_background_noise() {
        let mut filter = VoiceDenoiser::default();
        let mut seed = 17;
        let (mut before, mut after) = (0.0, 0.0);
        for index in 0..240 {
            let mut samples = std::array::from_fn(|_| f32::from(noise(&mut seed)) / 32768.);
            if index >= 160 {
                before += samples.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
            }
            filter.process(&mut samples);
            if index >= 160 {
                after += samples.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
            }
        }
        assert!(after < before * 0.5, "relative noise energy {}", after / before);
    }

    /// A deterministic loopback, with an attenuated copy of stereo playback reaching the mic
    /// after 70 ms. Compare identical samples and gain control with only the echo setting changed.
    #[test]
    fn echo_reference_removes_delayed_playback() {
        let with_echo = |enabled| {
            let mut processor =
                Processor::new(MicrophoneProcessing { echo_cancellation: enabled, noise_suppression: false });
            let mut seed = 19;
            let mut delay = [[0i16; MONO]; 7];
            let mut total = 0.;
            for i in 0..500 {
                let mut mic = delay[i % 7];
                let mut speaker = [0i16; BLOCK];
                for (pair, echo) in speaker.as_chunks_mut::<2>().0.iter_mut().zip(&mut delay[i % 7]) {
                    let sample = noise(&mut seed);
                    *pair = [sample, sample];
                    *echo = sample / 3;
                }
                processor.playback(&mut speaker, 1440).unwrap();
                processor.capture(&mut mic, 10).unwrap();
                if i >= 350 {
                    total += energy(&mic);
                }
            }
            total
        };
        let baseline = with_echo(false);
        let processed = with_echo(true);
        assert!(baseline > 1. && processed < baseline * 0.3, "relative echo energy {}", processed / baseline);
    }
}
