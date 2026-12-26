//! Muda a velocidade de uma fala sem mudar o tom: emenda trechos curtos da própria gravação, no
//! ponto em que as ondas melhor se encaixam (WSOLA).

use rodio::{ChannelCount, SampleRate, Source};
use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::Duration,
};

/// Velocidade escolhida, compartilhada por tudo que toca, e até onde esta fonte já foi.
pub struct Pace {
    /// Bits de um `f32`.
    speed: Arc<AtomicU32>,
    consumed: AtomicU64,
}

impl Pace {
    pub fn new(speed: Arc<AtomicU32>) -> Self {
        Self { speed, consumed: AtomicU64::new(0) }
    }

    fn speed(&self) -> f32 {
        f32::from_bits(self.speed.load(Ordering::Relaxed))
    }

    /// Quanto da gravação original já tocou.
    pub fn consumed_ms(&self) -> u64 {
        self.consumed.load(Ordering::Relaxed)
    }
}

pub struct Stretch<S> {
    inner: S,
    pace: Arc<Pace>,
    channels: usize,
    rate: u32,
    /// Trecho da entrada ainda em uso, intercalado, a partir do quadro `base`.
    input: Vec<f32>,
    base: usize,
    ended: bool,
    /// Onde o próximo trecho deveria começar.
    at: f64,
    /// Continuação natural do trecho anterior.
    tail: usize,
    output: Vec<f32>,
    position: usize,
}

impl<S: Source> Stretch<S> {
    pub fn new(inner: S, pace: Arc<Pace>) -> Self {
        let channels = usize::from(inner.channels().get());
        let rate = inner.sample_rate().get();
        Self {
            inner,
            pace,
            channels,
            rate,
            input: Vec::new(),
            base: 0,
            ended: false,
            at: 0.0,
            tail: 0,
            output: Vec::new(),
            position: 0,
        }
    }

    fn frames(&self) -> usize {
        self.base + self.input.len() / self.channels
    }

    fn fill(&mut self, end: usize) {
        while !self.ended && self.frames() < end {
            for _ in 0..self.channels {
                match self.inner.next() {
                    Some(sample) => self.input.push(sample),
                    None => self.ended = true,
                }
            }
        }
    }

    /// Zero depois do fim.
    fn sample(&self, frame: usize, channel: usize) -> f32 {
        let index = (frame - self.base) * self.channels + channel;
        self.input.get(index).copied().unwrap_or(0.0)
    }

    fn mono(&self, frame: usize) -> f32 {
        (0..self.channels).map(|channel| self.sample(frame, channel)).sum()
    }

    /// Começo, perto de `want`, cuja onda mais se parece com a continuação do trecho anterior.
    fn best_start(&self, want: usize, search: usize, length: usize) -> usize {
        let score = |start: usize| {
            let (mut product, mut energy) = (0.0f32, f32::EPSILON);
            for offset in (0..length).step_by(4) {
                let sample = self.mono(start + offset);
                product += sample * self.mono(self.tail + offset);
                energy += sample * sample;
            }
            product / energy.sqrt()
        };
        let from = want.saturating_sub(search).max(self.base);
        (from..=want + search)
            .step_by(2)
            .map(|start| (start, score(start)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(want, |(start, _)| start)
    }

    fn report(&self, frames: usize) {
        let ms = frames as u64 * 1_000 / u64::from(self.rate);
        self.pace.consumed.store(ms, Ordering::Relaxed);
    }

    /// Produz os próximos 20 ms.
    fn render(&mut self) -> Option<()> {
        let step = self.rate as usize / 50;
        let search = self.rate as usize / 100;
        let want = self.at.round() as usize;
        self.fill((self.tail + step).max(want + search + step));
        if self.ended && want >= self.frames() {
            self.report(self.frames());
            return None;
        }
        let speed = self.pace.speed();
        // Na velocidade original o som sai intacto.
        let start = if (speed - 1.0).abs() < f32::EPSILON && self.tail.abs_diff(want) <= search {
            self.tail
        } else if want == 0 {
            0
        } else {
            self.best_start(want, search, step)
        };
        self.output.clear();
        for offset in 0..step {
            let weight = offset as f32 / step as f32;
            for channel in 0..self.channels {
                let before = self.sample(self.tail + offset, channel);
                let after = self.sample(start + offset, channel);
                self.output.push(before + (after - before) * weight);
            }
        }
        self.position = 0;
        self.tail = start + step;
        self.at += step as f64 * f64::from(speed);
        self.report((self.at as usize).min(self.frames()));
        let keep = self.tail.min((self.at as usize).saturating_sub(search));
        let drop = (keep.saturating_sub(self.base) * self.channels).min(self.input.len());
        self.input.drain(..drop);
        self.base += drop / self.channels;
        Some(())
    }
}

impl<S: Source> Iterator for Stretch<S> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.position >= self.output.len() {
            self.render()?;
        }
        let sample = self.output.get(self.position).copied();
        self.position += 1;
        sample
    }
}

impl<S: Source> Source for Stretch<S> {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> ChannelCount {
        self.inner.channels()
    }

    fn sample_rate(&self) -> SampleRate {
        self.inner.sample_rate()
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::buffer::SamplesBuffer;
    use std::num::NonZero;

    /// Dois segundos de 440 Hz.
    fn tone() -> Vec<f32> {
        (0..96_000).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / 48_000.0).sin() * 0.5).collect()
    }

    fn stretched(speed: f32) -> (Vec<f32>, u64) {
        let source = SamplesBuffer::new(NonZero::<u16>::MIN, NonZero::new(48_000).unwrap(), tone());
        let pace = Arc::new(Pace::new(Arc::new(AtomicU32::new(speed.to_bits()))));
        let out = Stretch::new(source, Arc::clone(&pace)).collect();
        (out, pace.consumed_ms())
    }

    #[test]
    fn normal_speed_is_untouched() {
        let (out, consumed) = stretched(1.0);
        assert_eq!(out[..96_000], tone()[..]);
        assert_eq!(consumed, 2_000);
    }

    #[test]
    fn changes_duration_and_keeps_the_pitch() {
        for speed in [0.5f32, 1.5, 2.0] {
            let (out, consumed) = stretched(speed);
            let seconds = out.len() as f32 / 48_000.0;
            assert!((seconds - 2.0 / speed).abs() < 0.05, "{speed}x: {seconds} s");
            assert_eq!(consumed, 2_000);
            // Sem o fim, que já é silêncio.
            let body = &out[..out.len() - 4_800];
            let rising = body.windows(2).filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count();
            let pitch = rising as f32 / (body.len() as f32 / 48_000.0);
            assert!((pitch - 440.0).abs() < 8.0, "{speed}x: {pitch} Hz");
        }
    }
}
