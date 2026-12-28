//! Run the Windows LiveKit SDK on a dedicated Tokio thread with separate workers for audio input and
//! output, camera and screen capture.

mod actor;
mod audio;
mod camera;
mod loopback;
mod mixer;
mod processing;
pub use processing::VoiceDenoiser;
mod screen;
mod video;
mod voice;

use crate::{CallEngine, Connect, ConnectionId, EngineEvent, EngineEvents, ParticipantId};
use actor::Msg;
use futures_channel::mpsc;
use salve_api::{MediaDeviceId, MicrophoneProcessing, ShareAudio, ShareSourceId, TrackId, VideoOutput};
use std::{rc::Rc, sync::Arc, thread::JoinHandle};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};

/// Windows call engine. Safe to move between threads.
pub struct Engine {
    commands: UnboundedSender<Msg>,
    mic: audio::MicGate,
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
            .map_err(|error| log::error!(error:? = error; "Could not create call thread"))
            .ok();
        (Self { commands, mic: audio::MicGate::default(), frames, thread }, receiver)
    }

    fn post(&self, message: Msg) {
        // Only fails if the engine thread has exited. Record the error locally.
        if self.commands.send(message).is_err() {
            log::error!("Call engine is no longer running");
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.mic.mute();
        self.post(Msg::Shutdown);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("Call thread panicked");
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
        self.mic.mute();
        self.post(Msg::Leave);
    }
    fn set_key(&self, participant: &ParticipantId, index: u8, key: &[u8]) {
        self.post(Msg::SetKey(participant.clone(), index, key.to_vec()));
    }
    fn use_sender_key(&self, index: u8) {
        self.post(Msg::UseSenderKey(index));
    }
    fn set_microphone(&self, on: bool) {
        let permit = if on {
            Some(self.mic.permit())
        } else {
            self.mic.mute();
            None
        };
        self.post(Msg::Microphone(permit));
    }
    fn set_microphone_processing(&self, options: MicrophoneProcessing) {
        self.post(Msg::Processing(options));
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
