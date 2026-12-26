//! Lado Windows do teste de interoperabilidade (ver `tests/interop/run.mjs`). Usa o motor de
//! verdade contra um livekit-server local; os pedidos chegam por linhas em stdin.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    windows::main()
}

#[cfg(windows)]
mod windows {
    use livekit_api::access_token::{AccessToken, VideoGrants};
    use salve_api::{ShareAudio, SharePicker, ShareSourceId, TrackId, VideoOutput};
    use salve_calls::{CallEngine, Connect, ConnectionId, Engine, EngineEvent, ParticipantId, TrackSource};
    use std::{
        collections::{BTreeMap, VecDeque},
        io::BufRead,
        rc::Rc,
        sync::mpsc,
        time::{Duration, Instant},
    };
    use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

    /// Chave só de teste; a Web deriva os mesmos bytes.
    fn key(identity: &str, index: u8) -> [u8; 32] {
        let mut out = [index; 32];
        for (target, byte) in out.iter_mut().zip(identity.bytes().cycle()) {
            *target ^= byte;
        }
        out
    }

    fn token(identity: &str) -> Result<String, Box<dyn std::error::Error>> {
        Ok(AccessToken::with_api_key("devkey", "salve-dev-secret-only-for-local-tests-0123456789")
            .with_identity(identity)
            .with_grants(VideoGrants { room_join: true, room: "salve".into(), ..Default::default() })
            .to_jwt()?)
    }

    /// Amplitude de uma frequência (Goertzel), com 1 sendo o volume máximo.
    fn tone(samples: &[f32], frequency: f32) -> f32 {
        let c = 2.0 * (std::f32::consts::TAU * frequency / 48_000.0).cos();
        let (mut a, mut b) = (0.0_f32, 0.0_f32);
        for &x in samples {
            (a, b) = (x + c * a - b, a);
        }
        (a * a + b * b - c * a * b).max(0.0).sqrt() * 2.0 / samples.len().max(1) as f32
    }

    /// O que este processo está tocando, medido pelo loopback do próprio Windows.
    fn listen(samples: mpsc::Sender<Vec<f32>>) -> Result<(), Box<dyn std::error::Error>> {
        let _ = wasapi::initialize_mta();
        let mut client = AudioClient::new_application_loopback_client(std::process::id(), true)?;
        let format = WaveFormat::new(16, 16, SampleType::Int, 48_000, 1, None);
        let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 };
        client.initialize_client(&format, Direction::Capture, mode, None)?;
        let event = client.set_get_eventhandle()?;
        let capture = client.get_audiocaptureclient()?;
        client.start_stream()?;
        let mut bytes = VecDeque::new();
        loop {
            let _ = event.wait_for_event(100);
            while capture.get_next_packet_size()?.unwrap_or(0) > 0 {
                capture.read_from_device_to_deque(&mut bytes)?;
            }
            let block: Vec<f32> = bytes
                .drain(..bytes.len() & !1)
                .collect::<Vec<u8>>()
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| f32::from(i16::from_le_bytes(pair)) / 32768.0)
                .collect();
            if !block.is_empty() && samples.send(block).is_err() {
                return Ok(());
            }
        }
    }

    /// Toca um tom baixo na saída padrão, como um jogo faria.
    fn play(frequency: f32, seconds: u64) -> Result<(), Box<dyn std::error::Error>> {
        let _ = wasapi::initialize_mta();
        let device = DeviceEnumerator::new()?.get_default_device(Direction::Render)?;
        let mut client = device.get_iaudioclient()?;
        let format = WaveFormat::new(16, 16, SampleType::Int, 48_000, 1, None);
        let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 400_000 };
        client.initialize_client(&format, Direction::Render, mode, None)?;
        let event = client.set_get_eventhandle()?;
        let render = client.get_audiorenderclient()?;
        client.start_stream()?;
        let started = Instant::now();
        let mut n = 0_u64;
        while started.elapsed() < Duration::from_secs(seconds) {
            let frames = client.get_available_space_in_frames()?;
            let data: Vec<u8> = (0..frames)
                .flat_map(|_| {
                    let phase = n as f32 * frequency / 48_000.0 * std::f32::consts::TAU;
                    n += 1;
                    ((phase.sin() * 0.02 * 32767.0) as i16).to_le_bytes()
                })
                .collect();
            render.write_to_device(&data, None)?;
            let _ = event.wait_for_event(100);
        }
        Ok(())
    }

    struct State {
        engine: Engine,
        video: Rc<dyn VideoOutput>,
        /// Faixas de vídeo conhecidas, com o último número de quadro visto.
        videos: BTreeMap<TrackId, (String, u64, u32)>,
        sources: Vec<(ShareSourceId, String)>,
        heard: Vec<f32>,
    }

    impl State {
        fn event(&mut self, event: EngineEvent) {
            match &event {
                EngineEvent::TrackPublished { track, source, participant, .. }
                    if matches!(source, TrackSource::Camera | TrackSource::Screen) =>
                {
                    let label = format!("{}:{source:?}", participant.0);
                    self.videos.insert(track.clone(), (label, 0, 0));
                }
                EngineEvent::TrackUnpublished { track, .. } => {
                    self.videos.remove(track);
                }
                EngineEvent::Camera(Some(track)) => {
                    self.videos.insert(track.clone(), ("me:Camera".into(), 0, 0));
                }
                EngineEvent::Share(salve_api::ShareState::On { preview: Some(track), .. }) => {
                    self.videos.insert(track.clone(), ("me:Screen".into(), 0, 0));
                }
                EngineEvent::SharePicker(SharePicker::Sources(sources)) => {
                    self.sources =
                        sources.iter().map(|one| (one.id.clone(), one.title.to_string())).collect();
                    let thumbnails = sources.iter().filter(|one| one.thumbnail.is_some()).count();
                    println!("picker {} sources, {thumbnails} thumbnails", sources.len());
                    return;
                }
                EngineEvent::Devices(devices) => {
                    println!(
                        "devices microphones={} speakers={} cameras={}",
                        devices.microphones.len(),
                        devices.speakers.len(),
                        devices.cameras.len()
                    );
                    return;
                }
                _ => {}
            }
            println!("event {event:?}");
        }

        /// Uma linha por segundo com o que chegou.
        fn report(&mut self) {
            for (track, (label, seen, frames)) in &mut self.videos {
                let Some(frame) = self.video.latest_frame(track) else { continue };
                // Uma linha só quando há quadro novo, para o roteiro saber se o vídeo anda.
                if frame.sequence == *seen {
                    continue;
                }
                *seen = frame.sequence;
                *frames += 1;
                let middle = ((frame.height / 2 * frame.width + frame.width / 2) * 4) as usize;
                let pixel = &frame.bgra[middle..middle + 3];
                println!(
                    "video {label} {}x{} rgb={},{},{} frames={frames}",
                    frame.width, frame.height, pixel[2], pixel[1], pixel[0]
                );
            }
            let heard = std::mem::take(&mut self.heard);
            println!(
                "heard samples={} t550={:.5} t660={:.5} t880={:.5} peak={:.4}",
                heard.len(),
                tone(&heard, 550.0),
                tone(&heard, 660.0),
                tone(&heard, 880.0),
                heard.iter().fold(0.0_f32, |max, x| max.max(x.abs()))
            );
        }

        fn command(&mut self, line: &str) {
            let mut words = line.split_whitespace();
            let command = words.next().unwrap_or_default();
            let rest: Vec<&str> = words.collect();
            let on = rest.first() == Some(&"on");
            let engine = &self.engine;
            match (command, rest.as_slice()) {
                ("connect", [id, url, publish]) => match token("native") {
                    Ok(token) => engine.connect(Connect {
                        connection: ConnectionId((*id).into()),
                        url: (*url).into(),
                        token,
                        publish: *publish == "publish",
                        encrypted: true,
                    }),
                    Err(error) => println!("token: {error}"),
                },
                ("key", [identity, index]) => {
                    let index = index.parse().unwrap_or(0);
                    engine.set_key(&ParticipantId((*identity).into()), index, &key(identity, index));
                }
                ("use", [index]) => engine.use_sender_key(index.parse().unwrap_or(0)),
                ("mic", _) => engine.set_microphone(on),
                ("camera", _) => engine.set_camera(on),
                ("deafen", _) => engine.set_deafened(on),
                ("devices", _) => engine.refresh_devices(),
                ("sources", _) => engine.refresh_share_sources(),
                ("share", [audio, title @ ..]) => {
                    let title = title.join(" ");
                    let audio = match *audio {
                        "system" => ShareAudio::System,
                        "application" => ShareAudio::Application,
                        _ => ShareAudio::None,
                    };
                    match self.sources.iter().find(|(_, name)| name.contains(&title)) {
                        Some((id, _)) => engine.start_share(Some(id), audio),
                        None => println!("no source titled {title}; have {:?}", self.sources.len()),
                    }
                }
                ("stopshare", _) => engine.stop_share(),
                ("watch" | "unwatch", [who]) => {
                    let label = format!("{who}:Screen");
                    match self.videos.iter().find(|(_, (name, ..))| *name == label) {
                        Some((track, _)) => engine.set_watching(track, command == "watch"),
                        None => println!("no screen from {who}"),
                    }
                }
                ("volume", [who, percent]) => {
                    engine.set_participant_volume(
                        &ParticipantId((*who).into()),
                        percent.parse().unwrap_or(100),
                    );
                }
                ("sharevolume", [who, percent]) => {
                    engine.set_share_volume(&ParticipantId((*who).into()), percent.parse().unwrap_or(100));
                }
                ("leave", _) => engine.leave(),
                _ => println!("unknown command {line}"),
            }
        }
    }

    pub(super) fn main() -> Result<(), Box<dyn std::error::Error>> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
            ["token", identity] => println!("{}", token(identity)?),
            ["tone", frequency, seconds] => play(frequency.parse()?, seconds.parse()?)?,
            _ => run()?,
        }
        Ok(())
    }

    fn run() -> Result<(), Box<dyn std::error::Error>> {
        let (engine, mut events) = Engine::new();
        let video = engine.video();
        let mut state =
            State { engine, video, videos: BTreeMap::new(), sources: Vec::new(), heard: Vec::new() };
        let (samples, heard) = mpsc::channel();
        std::thread::spawn(move || {
            if let Err(error) = listen(samples) {
                println!("loopback: {error}");
            }
        });
        let (lines, input) = mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if lines.send(line).is_err() {
                    break;
                }
            }
        });
        let mut reported = Instant::now();
        loop {
            match input.recv_timeout(Duration::from_millis(10)) {
                Ok(line) if line == "quit" => return Ok(()),
                Ok(line) => state.command(&line),
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            while let Ok(event) = events.try_recv() {
                state.event(event);
            }
            state.heard.extend(heard.try_iter().flatten());
            if reported.elapsed() >= Duration::from_secs(1) {
                reported = Instant::now();
                state.report();
            }
        }
    }
}
