//! Telas e janelas: lista com miniaturas e captura pelo Windows Graphics Capture.
//!
//! O capturador do libwebrtc não passa de ~30 quadros por segundo em 1080p; este entrega um quadro
//! a cada mudança da imagem, até 60 por segundo.

use super::{audio::Worker, camera::Preview, loopback, video::Frames};
use libwebrtc::{
    native::yuv_helper,
    video_frame::{I420Buffer, VideoBuffer, VideoFrame, VideoRotation},
    video_source::{VideoResolution, native::NativeVideoSource},
};
use salve_api::{Failure, FailureKind, Frame, ShareAudio, ShareSource, ShareSourceId, ShareSourceKind};
use std::{
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use windows_capture::{
    capture::{Context, GraphicsCaptureApiHandler},
    frame::Frame as CapturedFrame,
    graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl},
    monitor::Monitor,
    settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, GraphicsCaptureItemType,
        MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    },
    window::Window,
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute},
        Gdi::{
            BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC,
            DeleteObject, GdiFlush, GetDC, GetMonitorInfoW, HALFTONE, HDC, MONITORINFO, ReleaseDC, SRCCOPY,
            SelectObject, SetStretchBltMode, StretchBlt,
        },
    },
    Storage::Xps::PrintWindow,
    UI::WindowsAndMessaging::{GetWindowRect, GetWindowThreadProcessId, IsHungAppWindow, IsIconic, IsWindow},
};

/// Inclui o conteúdo desenhado pela placa de vídeo (`PW_RENDERFULLCONTENT`).
const PW_RENDERFULLCONTENT: u32 = 2;

/// Máximo de quadros por segundo enviados.
pub(super) const FPS: u32 = 60;
/// Maior imagem enviada. Telas maiores são reduzidas mantendo a proporção.
const MAX_SIZE: (u32, u32) = (1920, 1080);
const THUMBNAIL_WIDTH: u32 = 320;
const PREVIEW_WIDTH: u32 = 640;

fn window_exists(id: u64) -> bool {
    // SAFETY: `IsWindow` aceita qualquer valor; um identificador velho só devolve falso.
    unsafe { IsWindow(id as usize as _) != 0 }
}

fn window_process(id: u64) -> Option<u32> {
    let mut process = 0;
    // SAFETY: o identificador pode ser inválido (a função devolve 0) e `process` é um destino válido.
    let thread = unsafe { GetWindowThreadProcessId(id as usize as _, &mut process) };
    (thread != 0).then_some(process)
}

/// Janelas do próprio Salve, minimizadas, suspensas, ocultas pelo sistema ou sem área (como os
/// intermediários dos diálogos de segurança do Windows) não são oferecidas.
fn shareable(id: u64) -> bool {
    let window = id as usize as HWND;
    let mut cloaked = 0_u32;
    // SAFETY: as três funções aceitam qualquer identificador; o destino tem o tamanho informado.
    let visible = unsafe {
        let result = DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        IsIconic(window) == 0 && IsHungAppWindow(window) == 0 && (result != 0 || cloaked == 0)
    };
    visible && has_area(window) && window_process(id) != Some(std::process::id())
}

fn has_area(window: HWND) -> bool {
    let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    // SAFETY: a função aceita qualquer identificador (devolve 0) e `rect` é um destino válido.
    let found = unsafe { GetWindowRect(window, &raw mut rect) != 0 };
    found && rect.right > rect.left && rect.bottom > rect.top
}

fn source_id(kind: ShareSourceKind, id: u64) -> ShareSourceId {
    let prefix = match kind {
        ShareSourceKind::Screen => "screen",
        ShareSourceKind::Window => "window",
    };
    ShareSourceId::new(format!("{prefix}:{id}"))
}

fn parse(id: &ShareSourceId) -> Option<(ShareSourceKind, u64)> {
    let (prefix, number) = id.as_str().split_once(':')?;
    let kind = match prefix {
        "screen" => ShareSourceKind::Screen,
        "window" => ShareSourceKind::Window,
        _ => return None,
    };
    Some((kind, number.parse().ok()?))
}

fn failure(error: impl std::fmt::Display) -> Failure {
    Failure::new(FailureKind::CaptureDenied, format!("captura de tela: {error}"))
}

fn gone() -> Failure {
    Failure::new(FailureKind::ShareSourceClosed, "a tela ou janela não existe mais")
}

/// O que capturar. A existência é conferida no fio da captura.
#[derive(Clone, Copy)]
pub(super) struct Chosen {
    kind: ShareSourceKind,
    id: u64,
}

impl Chosen {
    pub(super) fn parse(source: &ShareSourceId) -> Result<Self, Failure> {
        let (kind, id) = parse(source)
            .ok_or_else(|| Failure::new(FailureKind::NotFound, "fonte de captura desconhecida"))?;
        Ok(Self { kind, id })
    }

    /// Quais processos ouvir para o áudio pedido.
    pub(super) fn audio_target(&self, audio: ShareAudio) -> Option<loopback::Target> {
        match audio {
            ShareAudio::None => None,
            ShareAudio::System => Some(loopback::Target::AllButSalve),
            ShareAudio::Application => match self.kind {
                ShareSourceKind::Window => window_process(self.id).map(loopback::Target::Program),
                ShareSourceKind::Screen => None,
            },
        }
    }
}

/// Telas primeiro, depois janelas, ainda sem miniaturas.
pub(super) fn sources() -> Result<Vec<ShareSource>, Failure> {
    // Saber antes se o som do computador pode ir junto.
    let has_audio = loopback::Loopback::open(loopback::Target::AllButSalve)
        .map_err(|error| log::info!("sem áudio na transmissão: {error}"))
        .is_ok();
    let audio = |kind| -> Arc<[ShareAudio]> {
        match kind {
            _ if !has_audio => Arc::from([ShareAudio::None]),
            ShareSourceKind::Window => {
                Arc::from([ShareAudio::Application, ShareAudio::System, ShareAudio::None])
            }
            ShareSourceKind::Screen => Arc::from([ShareAudio::System, ShareAudio::None]),
        }
    };
    let source = |kind, id: u64, title: String| ShareSource {
        id: source_id(kind, id),
        kind,
        title: title.into(),
        thumbnail: None,
        audio: audio(kind),
    };
    // Telas não têm título; o número é o que a interface mostra.
    let screens = Monitor::enumerate().map_err(failure)?.into_iter().enumerate().map(|(index, monitor)| {
        source(ShareSourceKind::Screen, monitor.as_raw_hmonitor() as u64, (index + 1).to_string())
    });
    let windows = Window::enumerate().map_err(failure)?.into_iter().filter_map(|window| {
        let id = window.as_raw_hwnd() as u64;
        let title = window.title().ok().filter(|title| !title.is_empty())?;
        shareable(id).then(|| source(ShareSourceKind::Window, id, title))
    });
    Ok(screens.chain(windows).collect())
}

/// Reduz (vizinho mais próximo) um quadro BGRA com `stride` bytes por linha.
fn shrink(data: &[u8], stride: usize, size: (u32, u32), max_width: u32, bgra: &mut Vec<u8>) -> (u32, u32) {
    let width = max_width.min(size.0).max(1);
    let height = (size.1 * width / size.0.max(1)).max(1);
    bgra.clear();
    for y in 0..height {
        let row = (y * size.1 / height) as usize * stride;
        for x in 0..width {
            let pixel = row + (x * size.0 / width) as usize * 4;
            bgra.extend_from_slice(&[data[pixel], data[pixel + 1], data[pixel + 2], 255]);
        }
    }
    (width, height)
}

/// Desenha pelo GDI em um bitmap BGRA do tamanho pedido. Responde em milissegundos, diferente do
/// primeiro quadro da captura usada na transmissão.
fn gdi_frame(width: i32, height: i32, draw: impl FnOnce(HDC) -> bool) -> Option<Frame> {
    if width <= 0 || height <= 0 || width > 16_384 || height > 16_384 {
        return None;
    }
    let mut header = BITMAPINFO::default();
    header.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    header.bmiHeader.biWidth = width;
    // Altura negativa: linhas de cima para baixo.
    header.bmiHeader.biHeight = -height;
    header.bmiHeader.biPlanes = 1;
    header.bmiHeader.biBitCount = 32;
    let mut bits = std::ptr::null_mut();
    // SAFETY: o contexto e o bitmap criados aqui são liberados antes de sair; `bits` aponta para
    // `width * height * 4` bytes enquanto o bitmap existe, e só é lido nesse intervalo.
    unsafe {
        let context = CreateCompatibleDC(std::ptr::null_mut());
        if context.is_null() {
            return None;
        }
        let bitmap = CreateDIBSection(context, &header, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
        let mut frame = None;
        if !bitmap.is_null() && !bits.is_null() {
            let previous = SelectObject(context, bitmap);
            if draw(context) {
                GdiFlush();
                let size = (width as u32, height as u32);
                let data =
                    std::slice::from_raw_parts(bits.cast::<u8>(), size.0 as usize * size.1 as usize * 4);
                let mut bgra = Vec::new();
                let (width, height) = shrink(data, size.0 as usize * 4, size, THUMBNAIL_WIDTH, &mut bgra);
                frame = Some(Frame { width, height, bgra: bgra.into(), sequence: 1 });
            }
            SelectObject(context, previous);
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(context);
        frame
    }
}

fn window_thumbnail(id: u64) -> Option<Frame> {
    let window = id as usize as HWND;
    let mut area = RECT::default();
    // SAFETY: identificadores inválidos fazem as duas funções falharem sem efeito.
    if unsafe { IsHungAppWindow(window) != 0 || GetWindowRect(window, &mut area) == 0 } {
        return None;
    }
    gdi_frame(area.right - area.left, area.bottom - area.top, |context| {
        // SAFETY: `context` é válido durante a chamada.
        unsafe { PrintWindow(window, context, PW_RENDERFULLCONTENT) != 0 }
    })
}

fn screen_thumbnail(id: u64) -> Option<Frame> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: `info` tem o tamanho declarado; um monitor inválido só faz a função falhar.
    if unsafe { GetMonitorInfoW(id as usize as _, &mut info) } == 0 {
        return None;
    }
    let area = info.rcMonitor;
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let small = THUMBNAIL_WIDTH as i32;
    let small_height = (i64::from(height) * i64::from(small) / i64::from(width.max(1))) as i32;
    gdi_frame(small, small_height, |context| {
        // SAFETY: o contexto da área de trabalho é devolvido logo após o uso.
        unsafe {
            let screen = GetDC(std::ptr::null_mut());
            SetStretchBltMode(context, HALFTONE);
            let copied = StretchBlt(
                context,
                0,
                0,
                small,
                small_height,
                screen,
                area.left,
                area.top,
                width,
                height,
                SRCCOPY,
            );
            ReleaseDC(std::ptr::null_mut(), screen);
            copied != 0
        }
    })
}

pub(super) fn thumbnail(source: &ShareSourceId) -> Option<Frame> {
    match parse(source)? {
        (ShareSourceKind::Window, id) => window_thumbnail(id),
        (ShareSourceKind::Screen, id) => screen_thumbnail(id),
    }
}

fn fit(width: u32, height: u32) -> (u32, u32) {
    let (max_width, max_height) = MAX_SIZE;
    if width <= max_width && height <= max_height {
        return (width & !1, height & !1);
    }
    let scale = f64::min(f64::from(max_width) / f64::from(width), f64::from(max_height) / f64::from(height));
    let shrink = |side: u32| (f64::from(side) * scale) as u32 & !1;
    (shrink(width).max(2), shrink(height).max(2))
}

/// Último quadro convertido, reenviado enquanto a imagem não muda.
#[derive(Default)]
struct Latest {
    frame: Option<(NativeVideoSource, VideoFrame<I420Buffer>)>,
    sent: Option<Instant>,
}

type Started = Box<dyn FnOnce(NativeVideoSource, Arc<str>) + Send>;
type Shared = Arc<Mutex<Latest>>;

/// O que o fio da captura do Windows precisa para cada quadro.
struct Flags {
    runtime: tokio::runtime::Handle,
    frames: Arc<Frames>,
    preview: Preview,
    title: Arc<str>,
    started: Started,
    latest: Shared,
    closed: Arc<AtomicBool>,
}

struct Handler {
    flags: Flags,
    started: Option<Started>,
    source: Option<NativeVideoSource>,
    full: Option<I420Buffer>,
    clock: Instant,
    due: Instant,
    preview_due: Instant,
    small: Vec<u8>,
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = Flags;
    type Error = Failure;

    fn new(context: Context<Flags>) -> Result<Self, Failure> {
        let mut flags = context.flags;
        let started = std::mem::replace(&mut flags.started, Box::new(|_, _| {}));
        let now = Instant::now();
        Ok(Self {
            flags,
            started: Some(started),
            source: None,
            full: None,
            clock: now,
            due: now,
            preview_due: now,
            small: Vec::new(),
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut CapturedFrame,
        _: InternalCaptureControl,
    ) -> Result<(), Failure> {
        // Telas de 120 Hz ou mais entregam além do que se envia.
        let period = Duration::from_secs(1) / FPS;
        if Instant::now() + period / 4 < self.due {
            return Ok(());
        }
        self.due = (self.due + period).max(Instant::now());
        let size = (frame.width() & !1, frame.height() & !1);
        if size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        let mut buffer = frame.buffer().map_err(failure)?;
        let stride = buffer.row_pitch();
        let data = buffer.as_raw_buffer();
        // O buffer só é recriado quando a janela muda de tamanho.
        let mut i420 = match self.full.take() {
            Some(buffer) if (buffer.width(), buffer.height()) == size => buffer,
            _ => I420Buffer::new(size.0, size.1),
        };
        let (stride_y, stride_u, stride_v) = i420.strides();
        let (y, u, v) = i420.data_mut();
        yuv_helper::argb_to_i420(
            data,
            stride,
            y,
            stride_y,
            u,
            stride_u,
            v,
            stride_v,
            size.0 as i32,
            size.1 as i32,
        );
        let (width, height) = fit(size.0, size.1);
        let scaled = if (width, height) == size {
            i420
        } else {
            let scaled = i420.scale(width as i32, height as i32);
            self.full = Some(i420);
            scaled
        };
        let _runtime = self.flags.runtime.enter();
        let source = self.source.get_or_insert_with(|| {
            let source = NativeVideoSource::new(VideoResolution { width, height }, true);
            if let Some(started) = self.started.take() {
                started(source.clone(), Arc::clone(&self.flags.title));
            }
            source
        });
        let mut video = VideoFrame::new(VideoRotation::VideoRotation0, scaled);
        video.timestamp_us = self.clock.elapsed().as_micros() as i64;
        source.capture_frame(&video);
        let mut latest = self.flags.latest.lock().unwrap_or_else(PoisonError::into_inner);
        latest.frame = Some((source.clone(), video));
        latest.sent = Some(Instant::now());
        drop(latest);
        // Prévia local, pequena e a poucos quadros: só para conferir o que está sendo transmitido.
        if self.preview_due.elapsed() >= Duration::from_millis(100) {
            self.preview_due = Instant::now();
            if let Some(track) = self.flags.preview.lock().unwrap_or_else(PoisonError::into_inner).clone() {
                let (width, height) = shrink(data, stride as usize, size, PREVIEW_WIDTH, &mut self.small);
                self.flags.frames.publish(&track, width, height, |bgra| bgra.copy_from_slice(&self.small));
            }
        }
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Failure> {
        self.flags.closed.store(true, Ordering::Relaxed);
        Ok(())
    }
}

/// Captura a fonte até ser solto. `started` é chamado no primeiro quadro, com a fonte de vídeo a
/// publicar; `ended`, se a captura acabar sozinha (janela fechada, tela removida). A captura nunca
/// recomeça sozinha.
pub(super) fn start(
    chosen: Chosen,
    frames: Arc<Frames>,
    preview: Preview,
    started: impl FnOnce(NativeVideoSource, Arc<str>) + Send + 'static,
    ended: impl FnOnce(Failure) + Send + 'static,
) -> Result<Worker, Failure> {
    let runtime = tokio::runtime::Handle::current();
    Worker::spawn("salve-screen", move |stop| {
        let started: Started = Box::new(started);
        if let Err(error) = run(chosen, stop, runtime, frames, preview, started) {
            ended(error);
        }
    })
}

fn run(
    chosen: Chosen,
    stop: &AtomicBool,
    runtime: tokio::runtime::Handle,
    frames: Arc<Frames>,
    preview: Preview,
    started: Started,
) -> Result<(), Failure> {
    let latest = Shared::default();
    let closed = Arc::new(AtomicBool::new(false));
    let flags = |title: Arc<str>| Flags {
        runtime,
        frames,
        preview,
        title,
        started,
        latest: Arc::clone(&latest),
        closed: Arc::clone(&closed),
    };
    let control = match chosen.kind {
        ShareSourceKind::Window => {
            if !window_exists(chosen.id) {
                return Err(gone());
            }
            let window = Window::from_raw_hwnd(chosen.id as usize as _);
            let title = window.title().map_err(failure)?.into();
            Handler::start_free_threaded(settings(window, flags(title))?)
        }
        ShareSourceKind::Screen => {
            let monitors = Monitor::enumerate().map_err(failure)?;
            let index = monitors
                .iter()
                .position(|monitor| monitor.as_raw_hmonitor() as u64 == chosen.id)
                .ok_or_else(gone)?;
            Handler::start_free_threaded(settings(monitors[index], flags((index + 1).to_string().into()))?)
        }
    }
    .map_err(failure)?;

    let began = Instant::now();
    let result = loop {
        std::thread::sleep(Duration::from_millis(50));
        if stop.load(Ordering::Relaxed) {
            break Ok(());
        }
        // O aviso de fechamento pode não vir; o Windows responde se a janela ainda existe.
        if closed.load(Ordering::Relaxed)
            || (chosen.kind == ShareSourceKind::Window && !window_exists(chosen.id))
        {
            break Err(Failure::new(FailureKind::ShareSourceClosed, "a fonte transmitida fechou"));
        }
        if control.is_finished() {
            break Err(failure("a captura parou"));
        }
        // Sem mudança na imagem não há quadros novos; quem começa a assistir precisa de um.
        let mut last = latest.lock().unwrap_or_else(PoisonError::into_inner);
        let Latest { frame, sent } = &mut *last;
        match (frame, sent) {
            (Some((source, frame)), Some(sent)) if sent.elapsed() >= Duration::from_millis(500) => {
                frame.timestamp_us += sent.elapsed().as_micros() as i64;
                source.capture_frame(frame);
                *sent = Instant::now();
            }
            (None, _) if began.elapsed() > Duration::from_secs(10) => {
                break Err(failure("a fonte não entregou nenhum quadro"));
            }
            _ => {}
        }
    };
    if let Err(error) = control.stop() {
        log::warn!("ao encerrar a captura: {error}");
    }
    result
}

fn settings<T: TryInto<GraphicsCaptureItemType>>(
    item: T,
    flags: Flags,
) -> Result<Settings<Flags, T>, Failure> {
    let interval = if GraphicsCaptureApi::is_minimum_update_interval_supported().map_err(failure)? {
        MinimumUpdateIntervalSettings::Custom(Duration::from_millis(15))
    } else {
        MinimumUpdateIntervalSettings::Default
    };
    Ok(Settings::new(
        item,
        CursorCaptureSettings::WithCursor,
        DrawBorderSettings::Default,
        SecondaryWindowSettings::Default,
        interval,
        DirtyRegionSettings::Default,
        ColorFormat::Bgra8,
        flags,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Olha a tela de verdade; rode à mão com `--ignored --nocapture`. Nada é gravado.
    #[test]
    #[ignore = "precisa de uma área de trabalho com janelas"]
    fn every_source_has_a_thumbnail() {
        for source in sources().expect("lista de fontes") {
            let started = Instant::now();
            let size = thumbnail(&source.id).map(|frame| (frame.width, frame.height));
            println!("{:?} {size:?} {:?}", source.kind, started.elapsed());
        }
    }

    #[test]
    fn fits_in_1080p_keeping_even_sides() {
        assert_eq!(fit(1920, 1080), (1920, 1080));
        assert_eq!(fit(3840, 2160), (1920, 1080));
        assert_eq!(fit(2560, 1600), (1728, 1080));
        assert_eq!(fit(641, 401), (640, 400));
    }

    #[test]
    fn source_ids_round_trip() {
        let id = source_id(ShareSourceKind::Window, 42);
        assert_eq!(parse(&id), Some((ShareSourceKind::Window, 42)));
        assert_eq!(parse(&ShareSourceId::new("x:1")), None);
    }
}
