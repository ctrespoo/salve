//! Audio level for the UI only. Run on 10 ms microphone frames after processing, before
//! transmission or playback gain. No buffering on onset. Keep js/activity.js in sync.
use std::time::{Duration, Instant};

const HOLD: Duration = Duration::from_millis(180);

#[derive(Default)]
pub(super) struct Meter {
    until: Option<Instant>,
    last: Option<bool>,
}

impl Meter {
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.until
    }

    /// Emit only the first observation and transitions. An empty block advances a silent device.
    pub(super) fn observe(&mut self, samples: &[i16], now: Instant) -> Option<bool> {
        if !samples.is_empty() && audible(samples, self.until.is_some()) {
            self.until = Some(now + HOLD);
        } else if self.until.is_some_and(|until| now >= until) {
            self.until = None;
        }
        let active = self.until.is_some();
        (self.last.replace(active) != Some(active)).then_some(active)
    }
}

fn audible(samples: &[i16], speaking: bool) -> bool {
    let (mut sum, mut energy, mut peak) = (0i64, 0i64, 0i64);
    for &sample in samples {
        let x = i64::from(sample);
        sum += x;
        energy += x * x;
        peak = peak.max(x.abs());
    }
    // Ignore DC offsets and isolated clicks. Around -48 dBFS onset and 6 dB hysteresis.
    let n = samples.len() as f64;
    let power = (energy as f64 - sum as f64 * sum as f64 / n) / n;
    let threshold = if speaking { 0.002 } else { 0.004 } * 32768.;
    power >= threshold * threshold && ((peak * peak) as f64) < power * 100.
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(level: f32) -> [i16; 480] {
        std::array::from_fn(|n| (level * (n as f32 * 0.052).sin()) as i16)
    }

    #[test]
    fn first_block_lights_the_indicator_and_word_gaps_do_not_flicker() {
        let t = Instant::now();
        let after = |ms| t + Duration::from_millis(ms);
        let mut meter = Meter::default();
        assert_eq!(meter.observe(&tone(8.), t), Some(false));
        assert_eq!(meter.observe(&tone(310.), after(10)), Some(true));
        assert_eq!(meter.observe(&tone(310.), after(20)), None);
        assert_eq!(meter.observe(&[], after(80)), None);
        assert_eq!(meter.observe(&tone(125.), after(120)), None);
        assert_eq!(meter.deadline(), Some(after(300)));
        assert_eq!(meter.observe(&[], after(299)), None);
        assert_eq!(meter.observe(&[], after(300)), Some(false));
        assert_eq!(meter.observe(&tone(125.), after(310)), None);
        assert_eq!(meter.deadline(), None);
    }

    #[test]
    fn dc_offsets_background_and_single_clicks_are_not_speech() {
        let mut block = [i16::MIN; 960];
        assert!(!audible(&block, false));
        block.fill(0);
        block[123] = i16::MIN;
        assert!(!audible(&block, false));
        assert!(!audible(&tone(36.), false));
        assert!(audible(&tone(2000.), false));
    }
}
