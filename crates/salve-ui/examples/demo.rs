//! The demo uses fictional accounts and simulated media.
#![cfg_attr(
    all(windows, not(debug_assertions), not(any(test, feature = "driver"))),
    windows_subsystem = "windows"
)]

use futures_channel::mpsc::{UnboundedSender, unbounded};
use salve_api::*;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    io::Cursor,
    rc::Rc,
    sync::Arc,
    time::Instant,
};

#[path = "demo/data.rs"]
mod data;
#[path = "demo/service.rs"]
mod service;
use data::*;
use service::Demo;

#[path = "demo/options.rs"]
mod options;
use options::flag;
#[path = "demo/samples.rs"]
mod samples;
use samples::sample;

fn main() {
    if !cfg!(feature = "driver") && std::env::var_os("GPUI_KIT_DRIVER").is_some() {
        eprintln!("Build the demo with --features driver before running it on a hidden desktop.");
        std::process::exit(2);
    }
    gpui_kit::application().with_assets(salve_ui::Assets).run(|cx| {
        let (tx, events) = unbounded();
        let backend = Rc::new(Demo::new(tx));
        // `slow` delays each command by three seconds while other commands and events keep flowing.
        if flag("slow")
            || flag("echo")
            || flag("refuse")
            || flag("send-failure")
            || flag("late-sync")
            || flag("late-channels")
            || flag("slow-queue")
        {
            let demo = Rc::downgrade(&backend);
            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(std::time::Duration::from_millis(40)).await;
                    let Some(service) = demo.upgrade() else { break };
                    service.poll();
                }
            })
            .detach();
        }
        backend.boot();
        if [
            "publish",
            "disconnect",
            "network-drop",
            "resume",
            "lose",
            "network-return",
            "thumbnails",
            "end",
            "declined",
            "timed-out",
            "answered",
            "reconnect",
        ]
        .into_iter()
        .any(flag)
        {
            let demo = backend.clone();
            cx.spawn(async move |cx| {
                for i in 1..=15 {
                    cx.background_executor().timer(std::time::Duration::from_millis(950)).await;
                    demo.animate(i);
                }
            })
            .detach();
        }
        let platform = Rc::new(Desktop {
            start: Instant::now(),
            update: Rc::new(Update(Cell::new(flag("update")))),
            player: Rc::new(Playback::default()),
        });
        let done_platform = platform.clone();
        let done =
            move |cx: &mut gpui_kit::App| salve_ui::open(done_platform, Connected { backend, events }, cx);
        if flag("splash") {
            use salve_ui::SplashState::*;
            let start = Instant::now();
            salve_ui::open_splash(
                platform,
                Box::new(move || match start.elapsed().as_millis() {
                    _ if flag("indeterminate") => Downloading { percent: None },
                    _ if flag("downloading") => Downloading { percent: Some(64) },
                    _ if flag("checking") => Checking,
                    _ if flag("restarting") => Restarting,
                    0..1500 => Checking,
                    1500..2200 => Downloading { percent: None },
                    ms @ 2200..5200 => Downloading { percent: Some(((ms - 2200) / 30) as u8) },
                    5200..6400 => Restarting,
                    _ => Done,
                }),
                Box::new(done),
                cx,
            );
        } else {
            done(cx)
        }
    });
}

struct Desktop {
    start: Instant,
    update: Rc<Update>,
    player: Rc<Playback>,
}
struct Update(Cell<bool>);
impl Updater for Update {
    fn state(&self) -> UpdateState {
        if self.0.get() {
            UpdateState::Ready {
                version: "0.2.0".into(),
                notes: Some(sample("Melhoramos a leitura do chat durante transmissões e corrigimos a seleção de janelas.").into()),
            }
        } else {
            UpdateState::UpToDate
        }
    }
    fn check(&self) {
        self.0.set(true)
    }
    fn restart_and_apply(&self) {
        self.0.set(false)
    }
}
#[derive(Default)]
struct Playback(RefCell<Option<(Instant, PlayerStatus)>>);
impl Player for Playback {
    fn set_speed(&self, speed: f32) {
        println!("speed {speed}")
    }
    fn play_audio(&self, id: &str, _: &str, _: Arc<[u8]>, from_ms: u64) {
        self.0.replace(Some((
            Instant::now(),
            PlayerStatus { id: id.into(), position_ms: from_ms, state: PlayerState::Playing },
        )));
    }
    fn open_video(&self, id: &str, _: &str, _: Arc<[u8]>) {
        println!("video {id}")
    }
    fn pause(&self) {
        if let Some(mut s) = self.status() {
            s.state = PlayerState::Paused;
            self.0.replace(Some((Instant::now(), s)));
        }
    }
    fn resume(&self) {
        if let Some(mut s) = self.status() {
            s.state = PlayerState::Playing;
            self.0.replace(Some((Instant::now(), s)));
        }
    }
    fn stop(&self) {
        self.0.take();
    }
    fn status(&self) -> Option<PlayerStatus> {
        let (start, mut s) = self.0.borrow().clone()?;
        if s.state == PlayerState::Playing {
            s.position_ms += start.elapsed().as_millis() as u64;
            if s.position_ms >= 12000 {
                s.state = PlayerState::Ended;
            }
        }
        Some(s)
    }
}
fn ready<T: 'static>(v: T) -> LocalFuture<Result<T, Failure>> {
    Box::pin(async move { Ok(v) })
}
struct Mic(Instant, Cell<Option<Instant>>, Cell<std::time::Duration>);
impl Recorder for Mic {
    fn elapsed_ms(&self) -> u64 {
        (self.1.get().unwrap_or_else(Instant::now) - self.0 - self.2.get()).as_millis() as u64
    }
    fn level(&self) -> f32 {
        self.0.elapsed().as_secs_f32().sin().abs()
    }
    fn paused(&self) -> bool {
        self.1.get().is_some()
    }
    fn pause(&self) {
        self.1.set(Some(Instant::now()))
    }
    fn resume(&self) {
        if let Some(start) = self.1.take() {
            self.2.set(self.2.get() + start.elapsed())
        }
    }
    fn finish(self: Box<Self>) -> LocalFuture<Result<Recording, Failure>> {
        self.preview()
    }
    fn preview(&self) -> LocalFuture<Result<Recording, Failure>> {
        ready(Recording {
            audio: Upload { file_name: "voz.wav".into(), mime: "audio/wav".into(), bytes: Arc::default() },
            duration_ms: self.elapsed_ms(),
            waveform: Arc::from([20, 60, 140, 230, 50, 100, 20]),
        })
    }
    fn cancel(self: Box<Self>) {}
}
impl Platform for Desktop {
    fn set_output_device(&self, device: Option<&MediaDeviceId>) {
        if flag("output") {
            eprintln!("output {device:?}")
        }
    }
    fn read_files(&self, _: Vec<std::path::PathBuf>) -> LocalFuture<Result<Vec<Upload>, Failure>> {
        self.pick_files(FileFilter::Any, true)
    }
    fn kind(&self) -> PlatformKind {
        if flag("web") { PlatformKind::Web } else { PlatformKind::Windows }
    }
    fn version(&self) -> &str {
        env!("CARGO_PKG_VERSION")
    }
    fn read_setting(&self, key: &str) -> Option<String> {
        match key {
            "scale" if flag("200") => Some("200".into()),
            "reduced" if flag("reduced") => Some("1".into()),
            "theme" if flag("light") => Some("light".into()),
            "chat_art" => {
                ["coast", "forest", "festival"].into_iter().find(|key| flag(key)).map(str::to_string)
            }
            "language" => Some(options::language().tag().into()),
            _ => None,
        }
    }
    fn write_setting(&self, key: &str, v: &str) -> bool {
        println!("{key} = {v}");
        !flag("no-storage")
    }
    fn open_url(&self, url: &str) {
        println!("URL {url}")
    }
    fn pick_files(&self, _: FileFilter, _: bool) -> LocalFuture<Result<Vec<Upload>, Failure>> {
        if flag("file") {
            return ready(vec![Upload {
                file_name: "tempos.csv".into(),
                mime: "text/csv".into(),
                bytes: Arc::from(b"lap,time\n1,94.20\n".as_slice()),
            }]);
        }
        ready(vec![Upload {
            file_name: "Curva do Sol.png".into(),
            mime: "image/png".into(),
            bytes: GAME.into(),
        }])
    }
    fn save_file(&self, u: Upload) -> LocalFuture<Result<(), Failure>> {
        println!("save {}", u.file_name);
        ready(())
    }
    fn play_sound(&self, s: Sound) {
        println!("play {s:?}")
    }
    fn stop_sound(&self, s: Sound) {
        println!("stop {s:?}")
    }
    fn player(&self) -> Rc<dyn Player> {
        self.player.clone()
    }
    fn start_recording(
        &self,
        _microphone: Option<&MediaDeviceId>,
        _processing: salve_api::MicrophoneProcessing,
    ) -> LocalFuture<Result<Box<dyn Recorder>, Failure>> {
        ready(Box::new(Mic(Instant::now(), Cell::default(), Cell::default())))
    }
    fn notify(&self, _: NotificationId, title: &str, body: &str) {
        println!("{title} · {body}")
    }
    fn utc_offset_minutes(&self, _: i64) -> i32 {
        0
    }
    fn now_ms(&self) -> i64 {
        NOW + self.start.elapsed().as_millis() as i64
    }
    fn system_prefers_dark(&self) -> Option<bool> {
        Some(true)
    }
    fn windows_download_url(&self) -> Option<String> {
        flag("web").then(|| "https://example.invalid/Salve.exe".into())
    }
    fn updater(&self) -> Option<Rc<dyn Updater>> {
        (!flag("web")).then(|| self.update.clone() as Rc<dyn Updater>)
    }
}

struct Frames {
    start: Instant,
    race: Frame,
    cam: Frame,
    images: HashMap<String, Arc<[u8]>>,
}
impl Frames {
    fn new() -> Self {
        let portraits = image::load_from_memory(PORTRAITS).expect("retratos.png");
        let mut images = HashMap::new();
        for i in 0..9 {
            let img = portraits.crop_imm(i % 3 * 418, i / 3 * 418, 418, 418).thumbnail(208, 208);
            let mut data = Cursor::new(Vec::new());
            img.write_to(&mut data, image::ImageFormat::Png).expect("png");
            images.insert(i.to_string(), Arc::from(data.into_inner()));
        }
        for (name, svg) in [
            ("laje", include_str!("../../../design/art/laje.svg")),
            ("floresta", include_str!("../../../design/art/floresta.svg")),
            ("pista", include_str!("../../../design/art/pista.svg")),
            ("cafe", include_str!("../../../design/art/cafe.svg")),
            ("onda", include_str!("../../../design/art/onda.svg")),
        ] {
            let tree = resvg::usvg::Tree::from_str(svg, &Default::default()).expect("svg");
            let mut pixmap = resvg::tiny_skia::Pixmap::new(160, 160).expect("pixmap");
            resvg::render(
                &tree,
                resvg::tiny_skia::Transform::from_scale(
                    160. / tree.size().width(),
                    160. / tree.size().height(),
                ),
                &mut pixmap.as_mut(),
            );
            images.insert(name.into(), pixmap.encode_png().expect("png").into());
        }
        images.insert("game".into(), GAME.into());
        let make = |img: image::DynamicImage| {
            let (width, height) = (img.width(), img.height());
            let mut pixels = img.into_rgba8().into_vec();
            for px in pixels.as_chunks_mut::<4>().0 {
                px.swap(0, 2)
            }
            Frame { width, height, bgra: pixels.into(), sequence: 1 }
        };
        let race = make(image::load_from_memory(GAME).expect("curva.png").thumbnail(1280, 720));
        let cam = make(portraits.crop_imm(836, 64, 418, 290));
        Self { start: Instant::now(), race, cam, images }
    }
}
impl VideoOutput for Frames {
    fn method(&self) -> VideoMethod {
        if flag("overlay") { VideoMethod::Overlay } else { VideoMethod::Frames }
    }
    fn latest_frame(&self, t: &TrackId) -> Option<Frame> {
        if t.as_str() == "sem-imagem"
            || (flag("first-frame") && t.as_str() == "race" && self.start.elapsed().as_secs() < 6)
        {
            return None;
        }
        Some(if t.as_str() == "cam" {
            Frame { sequence: self.start.elapsed().as_secs(), ..self.cam.clone() }
        } else {
            self.race.clone()
        })
    }
    fn size(&self, t: &TrackId) -> Option<(u32, u32)> {
        self.latest_frame(t).map(|v| (v.width, v.height))
    }
    fn place(&self, track: &TrackId, area: Option<Rect>, clip: Rect, _: f32, covers: &[Rect]) {
        if area.is_some() && !covers.is_empty() {
            println!("overlay {track} {clip:?} covers {covers:?}");
        }
    }
}
