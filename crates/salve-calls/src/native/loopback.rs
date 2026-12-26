//! Som de um programa, ou do computador todo menos o Salve, pelo loopback de processo do WASAPI
//! (Windows 10 2004 ou mais novo).

use super::audio::RATE;
use salve_api::{Failure, FailureKind};
use std::{
    collections::VecDeque,
    sync::atomic::{AtomicBool, Ordering},
};
use wasapi::{AudioClient, Direction, SampleType, StreamMode, WaveFormat};

/// Quais processos o loopback ouve.
#[derive(Clone, Copy, Debug)]
pub(super) enum Target {
    /// A árvore de processos de um programa.
    Program(u32),
    /// Tudo menos o próprio Salve, para a chamada não voltar em forma de eco.
    AllButSalve,
}

fn failure(error: wasapi::WasapiError) -> Failure {
    Failure::new(FailureKind::CaptureDenied, format!("loopback de áudio: {error}"))
}

/// Cliente pronto para capturar. Serve também para saber de antemão se o loopback funciona.
pub(super) struct Loopback {
    client: AudioClient,
}

impl Loopback {
    pub(super) fn open(target: Target) -> Result<Self, Failure> {
        let _ = wasapi::initialize_mta();
        let (process, include_tree) = match target {
            Target::Program(process) => (process, true),
            Target::AllButSalve => (std::process::id(), false),
        };
        let mut client =
            AudioClient::new_application_loopback_client(process, include_tree).map_err(failure)?;
        let format = WaveFormat::new(16, 16, SampleType::Int, RATE as usize, 2, None);
        let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 };
        client.initialize_client(&format, Direction::Capture, mode, None).map_err(failure)?;
        Ok(Self { client })
    }

    /// Entrega blocos de 10 ms em estéreo até `stop`. Silêncio não gera blocos.
    pub(super) fn run(self, stop: &AtomicBool, mut sink: impl FnMut(&[i16])) -> Result<(), Failure> {
        let event = self.client.set_get_eventhandle().map_err(failure)?;
        let capture = self.client.get_audiocaptureclient().map_err(failure)?;
        self.client.start_stream().map_err(failure)?;
        let mut bytes = VecDeque::new();
        let mut block = [0_i16; 960];
        while !stop.load(Ordering::Relaxed) {
            let _ = event.wait_for_event(100);
            while capture.get_next_packet_size().map_err(failure)?.unwrap_or(0) > 0 {
                capture.read_from_device_to_deque(&mut bytes).map_err(failure)?;
            }
            while bytes.len() >= block.len() * 2 {
                for sample in &mut block {
                    let low = bytes.pop_front().unwrap_or(0);
                    *sample = i16::from_le_bytes([low, bytes.pop_front().unwrap_or(0)]);
                }
                sink(&block);
            }
        }
        self.client.stop_stream().map_err(failure)
    }
}
