use crate::ParticipantId;
use salve_api::TrackId;
use std::collections::{HashMap, VecDeque};

/// 10 ms de áudio estéreo a 48 kHz.
pub(super) const BLOCK: usize = 960;
/// Atraso máximo acumulado por faixa; além disso o mais antigo é descartado.
const MAX_QUEUED: usize = BLOCK * 12;
/// Quanto acumular antes de começar a tocar, para absorver a irregularidade da entrega.
const PRIME: usize = BLOCK * 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Voice,
    Share,
}

struct Input {
    participant: ParticipantId,
    kind: Kind,
    queue: VecDeque<i16>,
    primed: bool,
}

/// Soma as vozes e o som das telas assistidas, com o volume de cada um.
#[derive(Default)]
pub(super) struct Mixer {
    inputs: HashMap<TrackId, Input>,
    volumes: HashMap<(ParticipantId, Kind), u16>,
    pub(super) deafened: bool,
}

impl Mixer {
    pub(super) fn add(&mut self, track: TrackId, participant: ParticipantId, kind: Kind) {
        self.inputs.insert(track, Input { participant, kind, queue: VecDeque::new(), primed: false });
    }

    pub(super) fn remove(&mut self, track: &TrackId) {
        self.inputs.remove(track);
    }

    pub(super) fn clear(&mut self) {
        self.inputs.clear();
        self.volumes.clear();
        self.deafened = false;
    }

    pub(super) fn set_volume(&mut self, participant: ParticipantId, kind: Kind, percent: u16) {
        self.volumes.insert((participant, kind), percent.min(200));
    }

    pub(super) fn push(&mut self, track: &TrackId, samples: &[i16]) {
        let Some(input) = self.inputs.get_mut(track) else { return };
        input.queue.extend(samples);
        let excess = input.queue.len().saturating_sub(MAX_QUEUED);
        input.queue.drain(..excess);
    }

    /// Preenche `out` (estéreo intercalado) com o próximo trecho.
    pub(super) fn mix(&mut self, out: &mut [i16]) {
        out.fill(0);
        for input in self.inputs.values_mut() {
            input.primed |= input.queue.len() >= PRIME;
            if !input.primed {
                continue;
            }
            let percent = self.volumes.get(&(input.participant.clone(), input.kind)).copied().unwrap_or(100);
            let gain = if self.deafened { 0 } else { i32::from(percent) };
            let available = input.queue.len().min(out.len());
            for (target, sample) in out.iter_mut().zip(input.queue.drain(..available)) {
                let sum = i32::from(*target) + i32::from(sample) * gain / 100;
                *target = sum.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            }
            if available < out.len() {
                input.primed = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled() -> (Mixer, ParticipantId) {
        let mut mixer = Mixer::default();
        let ana = ParticipantId("ana".into());
        mixer.add(TrackId::new("voz"), ana.clone(), Kind::Voice);
        mixer.push(&TrackId::new("voz"), &[1000; PRIME]);
        (mixer, ana)
    }

    #[test]
    fn volume_and_deafen() {
        let (mut mixer, ana) = filled();
        let mut out = [0; BLOCK];
        mixer.set_volume(ana, Kind::Voice, 50);
        mixer.mix(&mut out);
        assert_eq!(out[0], 500);
        mixer.deafened = true;
        mixer.mix(&mut out);
        assert_eq!(out[0], 0);
    }

    #[test]
    fn queue_is_bounded() {
        let (mut mixer, _) = filled();
        mixer.push(&TrackId::new("voz"), &vec![1; MAX_QUEUED * 2]);
        assert_eq!(mixer.inputs[&TrackId::new("voz")].queue.len(), MAX_QUEUED);
    }
}
