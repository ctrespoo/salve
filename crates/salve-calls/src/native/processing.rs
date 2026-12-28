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
            true,                      // automatic gain control
            true,                      // high-pass filter
            options.noise_suppression, // Reduce stationary noise before RNNoise.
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

    pub(super) fn suppression_enabled(&self) -> bool {
        self.options.noise_suppression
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

/// Keep inference off the shared playback lock. RNNoise consumes 10 ms of
/// unscaled 48 kHz PCM and retains one frame of overlap between calls.
#[derive(Default)]
pub(super) struct SpeechFilter {
    state: Option<Box<nnnoiseless::DenoiseState<'static>>>,
    gain: f32,
}

impl SpeechFilter {
    pub(super) fn process(&mut self, block: &mut [i16; MONO], enabled: bool) {
        if !enabled {
            *self = Self::default();
            return;
        }
        let state = self.state.get_or_insert_with(nnnoiseless::DenoiseState::new);
        let mut input = block.map(f32::from);
        soften_impulse(&mut input);
        const { assert!(MONO == nnnoiseless::DenoiseState::FRAME_SIZE) };
        let mut output = [0.; MONO];
        let speech = state.process_frame(&mut output, &input);
        // RNNoise can pass quiet noise through unchanged. Apply a soft floor
        // between words, opening immediately and releasing over 200 ms.
        let target = (0.15 + speech * 2.5).min(1.);
        let previous = self.gain;
        self.gain = target.max(previous - 0.05);
        let mut gain = previous.max(target);
        let step = (self.gain - gain) / MONO as f32;
        for (sample, filtered) in block.iter_mut().zip(output) {
            *sample = (filtered * gain).round() as i16;
            gain += step;
        }
    }
}

/// A switch click can carry most of a frame's energy in less than 1 ms.
/// Limit just that spike before it excites the denoiser's overlapping windows.
/// Distributed energy (speech and sustained tones) leaves the frame untouched.
fn soften_impulse(input: &mut [f32; MONO]) {
    let mut peak = 0;
    let mut energy = 0.;
    for (i, &sample) in input.iter().enumerate() {
        energy += sample * sample;
        if sample.abs() > input[peak].abs() {
            peak = i;
        }
    }
    if input[peak].powi(2) * 8. <= energy {
        return;
    }
    let start = peak.saturating_sub(24);
    let end = (peak + 25).min(MONO);
    let burst: f32 = input[start..end].iter().map(|v| v * v).sum();
    if burst > energy * 0.75 {
        for (i, sample) in input[start..end].iter_mut().enumerate() {
            let distance = (i + start).abs_diff(peak) as f32;
            *sample *= 0.1 + 0.9 * (distance / 24.).powi(2);
        }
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
    fn impulse_filter_preserves_sustained_signals_and_handles_frame_edges() {
        let mut tone = std::array::from_fn(|i| 5000. * (i as f32 * 0.1).sin());
        let original = tone;
        soften_impulse(&mut tone);
        assert_eq!(tone, original);
        for i in [0, MONO / 2, MONO - 1] {
            let mut click = [0.; MONO];
            click[i] = -16000.;
            soften_impulse(&mut click);
            assert!(click[i].abs() <= 1601.);
        }
    }

    #[test]
    fn speech_filter_reduces_background_and_isolated_clicks_and_can_be_bypassed() {
        let mut filter = SpeechFilter::default();
        let mut processor =
            Processor::new(MicrophoneProcessing { echo_cancellation: false, noise_suppression: true });
        let mut seed = 21;
        let mut before = 0.;
        let mut after = 0.;
        for i in 0..200 {
            let mut frame = std::array::from_fn(|_| noise(&mut seed) / 16);
            if i % 40 == 20 {
                frame[100..105].copy_from_slice(&[16000, -12000, 8000, -4000, 2000]);
            }
            processor.capture(&mut frame, 10).unwrap();
            before += energy(&frame);
            filter.process(&mut frame, true);
            after += energy(&frame);
        }
        // Include the last delayed output frame in the comparison.
        let mut tail = [0; MONO];
        filter.process(&mut tail, true);
        after += energy(&tail);
        assert!(after < before * 0.25, "relative noise energy {}", after / before);
        let mut raw = [123; MONO];
        filter.process(&mut raw, false);
        assert_eq!(raw, [123; MONO]);
        assert!(filter.state.is_none());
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
