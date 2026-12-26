//! Motor do Windows: um fio próprio com tokio roda o SDK do LiveKit; captura e reprodução de áudio,
//! câmera e tela ficam em fios dedicados.

mod actor;
mod audio;
mod camera;
mod loopback;
mod mixer;
mod screen;
mod video;

use crate::{CallEngine, Connect, ConnectionId, EngineEvent, EngineEvents, ParticipantId};
use actor::Msg;
use futures_channel::mpsc;
use salve_api::{MediaDeviceId, ShareAudio, ShareSourceId, TrackId, VideoOutput};
use std::{rc::Rc, sync::Arc, thread::JoinHandle};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// Motor de chamadas do Windows. Pode ser movido entre fios.
pub struct Engine {
    commands: UnboundedSender<Msg>,
    frames: Arc<video::Frames>,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn new() -> (Self, EngineEvents<EngineEvent>) {
        let (commands, inbox) = unbounded_channel();
        let (events, receiver) = mpsc::unbounded();
        let frames = Arc::new(video::Frames::default());
        let actor_frames = Arc::clone(&frames);
        let loopback = commands.clone();
        let thread = std::thread::Builder::new()
            .name("salve-calls".into())
            .spawn(move || actor::run(inbox, loopback, events, actor_frames))
            .map_err(|error| log::error!("não foi possível criar o fio das chamadas: {error}"))
            .ok();
        (Self { commands, frames, thread }, receiver)
    }

    fn post(&self, message: Msg) {
        // Só falha se o fio do motor morreu; não há a quem avisar além do registro.
        if self.commands.send(message).is_err() {
            log::error!("o motor de chamadas não está mais rodando");
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.post(Msg::Shutdown);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("o fio das chamadas terminou com pânico");
        }
    }
}

impl CallEngine for Engine {
    fn connect(&self, connect: Connect) {
        self.post(Msg::Connect(connect));
    }
    fn disconnect(&self, connection: &ConnectionId) {
        self.post(Msg::Disconnect(connection.clone()));
    }
    fn leave(&self) {
        self.post(Msg::Leave);
    }
    fn set_key(&self, participant: &ParticipantId, index: u8, key: &[u8]) {
        self.post(Msg::SetKey(participant.clone(), index, key.to_vec()));
    }
    fn use_sender_key(&self, index: u8) {
        self.post(Msg::UseSenderKey(index));
    }
    fn set_microphone(&self, on: bool) {
        self.post(Msg::Microphone(on));
    }
    fn set_camera(&self, on: bool) {
        self.post(Msg::Camera(on));
    }
    fn set_deafened(&self, deafened: bool) {
        self.post(Msg::Deafen(deafened));
    }
    fn refresh_share_sources(&self) {
        self.post(Msg::RefreshShareSources);
    }
    fn start_share(&self, source: Option<&ShareSourceId>, audio: ShareAudio) {
        self.post(Msg::StartShare(source.cloned(), audio));
    }
    fn stop_share(&self) {
        self.post(Msg::StopShare);
    }
    fn set_watching(&self, track: &TrackId, watching: bool) {
        self.post(Msg::Watch(track.clone(), watching));
    }
    fn set_participant_volume(&self, participant: &ParticipantId, percent: u16) {
        self.post(Msg::ParticipantVolume(participant.clone(), percent));
    }
    fn set_share_volume(&self, participant: &ParticipantId, percent: u16) {
        self.post(Msg::ShareVolume(participant.clone(), percent));
    }
    fn refresh_devices(&self) {
        self.post(Msg::RefreshDevices);
    }
    fn select_microphone(&self, device: Option<&MediaDeviceId>) {
        self.post(Msg::SelectMicrophone(device.cloned()));
    }
    fn select_speaker(&self, device: Option<&MediaDeviceId>) {
        self.post(Msg::SelectSpeaker(device.cloned()));
    }
    fn select_camera(&self, device: Option<&MediaDeviceId>) {
        self.post(Msg::SelectCamera(device.cloned()));
    }
    fn video(&self) -> Rc<dyn VideoOutput> {
        Rc::new(video::Output(Arc::clone(&self.frames)))
    }
}
