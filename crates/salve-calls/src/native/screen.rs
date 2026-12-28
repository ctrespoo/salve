//! List displays and windows with thumbnails and capture via Windows Graphics Capture.
//!
//! Queue a frame for each source change up to 60 fps. This avoids the lower frame rate observed with the
//! libwebrtc desktop capturer.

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
        mpsc,
    },
    time::{Duration, Instant},
};
use windows::{
    Graphics::Capture::{GraphicsCaptureAccess, GraphicsCaptureAccessKind},
    Security::Authorization::AppCapabilityAccess::{AppCapability, AppCapabilityAccessStatus as Access},
    Win32::Graphics::Direct3D11::{
        D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11DeviceContext,
        ID3D11Texture2D,
    },
    core::HSTRING,
};
use windows_capture::{
    capture::{CaptureControlError, Context, GraphicsCaptureApiError, GraphicsCaptureApiHandler},
    d3d11::StagingTexture,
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

/// Include GPU-rendered content (`PW_RENDERFULLCONTENT`).
const PW_RENDERFULLCONTENT: u32 = 2;

/// Maximum outgoing frame rate.
pub(super) const FPS: u32 = 60;
/// Maximum outgoing dimensions. Downscale larger displays while preserving the aspect ratio.
const MAX_SIZE: (u32, u32) = (1920, 1080);
const THUMBNAIL_WIDTH: u32 = 320;
// The UI redraws every 32 ms. Capture continues at up to 60 Hz even when preview is hidden.
const PREVIEW_PERIOD: Duration = Duration::from_nanos(1_000_000_000 / 30);

fn window_exists(id: u64) -> bool {
    // SAFETY: `IsWindow` accepts any handle value and returns false for an invalid window.
    unsafe { IsWindow(id as usize as _) != 0 }
}

fn window_process(id: u64) -> Option<u32> {
    let mut process = 0;
    // SAFETY: Invalid handles return zero, and `process` is a valid writable output.
    let thread = unsafe { GetWindowThreadProcessId(id as usize as _, &mut process) };
    (thread != 0).then_some(process)
}

/// Exclude Salve windows and minimized, suspended, cloaked or zero-area windows such as intermediary
/// Windows security dialogs.
fn shareable(id: u64) -> bool {
    let window = id as usize as HWND;
    let mut cloaked = 0_u32;
    // SAFETY: All three functions accept arbitrary handles. The output buffer has the supplied size.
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
    // SAFETY: Invalid handles return zero and `rect` is valid for writing.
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
    Failure::new(FailureKind::CaptureDenied, format!("Screen capture: {error}"))
}

fn gone() -> Failure {
    Failure::new(FailureKind::ShareSourceClosed, "The display or window is no longer available")
}

/// Validate source availability on the capture thread.
#[derive(Clone, Copy)]
pub(super) struct Chosen {
    kind: ShareSourceKind,
    id: u64,
}

impl Chosen {
    pub(super) fn parse(source: &ShareSourceId) -> Result<Self, Failure> {
        let (kind, id) =
            parse(source).ok_or_else(|| Failure::new(FailureKind::NotFound, "Unknown capture source"))?;
        Ok(Self { kind, id })
    }

    /// Processes to include in the selected audio capture.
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

// Automated tests need only their synthetic window. Avoid enumerating or
// generating thumbnails of the user's other windows or displays.
#[cfg(any(test, debug_assertions))]
fn fixture_window(title: &str) -> Option<ShareSource> {
    if !title.starts_with("salve-rtc-") && !title.starts_with("salve-preview-test-") {
        return None;
    }
    let window = Window::from_name(title).ok()?;
    let id = window.as_raw_hwnd() as u64;
    shareable(id).then(|| ShareSource {
        id: source_id(ShareSourceKind::Window, id),
        kind: ShareSourceKind::Window,
        title: title.into(),
        thumbnail: None,
        audio: Arc::from([ShareAudio::None]),
    })
}

/// List displays before windows. Add thumbnails separately.
pub(super) fn sources() -> Result<Vec<ShareSource>, Failure> {
    #[cfg(debug_assertions)]
    if let Some(name) = std::env::var_os("SALVE_TEST_CAPTURE") {
        let window = name.to_str().and_then(fixture_window);
        return Ok(window.into_iter().collect());
    }
    // Check support for capturing system audio in advance.
    let has_audio = loopback::Loopback::open(loopback::Target::AllButSalve)
        .map_err(|error| log::info!(error:? = error; "Screen sharing without audio"))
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
    // Displays have no titles. The UI uses this number.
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

/// Downsample a BGRA thumbnail with `stride` bytes per row using nearest-neighbor sampling.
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

/// Render into a BGRA bitmap at the requested size using GDI to avoid waiting for a full capture session's
/// first frame.
fn gdi_frame(width: i32, height: i32, draw: impl FnOnce(HDC) -> bool) -> Option<Frame> {
    if width <= 0 || height <= 0 || width > 16_384 || height > 16_384 {
        return None;
    }
    let mut header = BITMAPINFO::default();
    header.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    header.bmiHeader.biWidth = width;
    // A negative height selects top-down row order.
    header.bmiHeader.biHeight = -height;
    header.bmiHeader.biPlanes = 1;
    header.bmiHeader.biBitCount = 32;
    let mut bits = std::ptr::null_mut();
    // SAFETY: Release the context and bitmap before returning. The bitmap backs `bits` with `width * height
    // * 4` bytes, read only while it is alive.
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
    // SAFETY: Both functions fail without side effects on invalid handles.
    if unsafe { IsHungAppWindow(window) != 0 || GetWindowRect(window, &mut area) == 0 } {
        return None;
    }
    gdi_frame(area.right - area.left, area.bottom - area.top, |context| {
        // SAFETY: `context` remains valid for this call.
        unsafe { PrintWindow(window, context, PW_RENDERFULLCONTENT) != 0 }
    })
}

fn screen_thumbnail(id: u64) -> Option<Frame> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: `info` has the declared size. An invalid monitor causes the call to fail.
    if unsafe { GetMonitorInfoW(id as usize as _, &mut info) } == 0 {
        return None;
    }
    let area = info.rcMonitor;
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let small = THUMBNAIL_WIDTH as i32;
    let small_height = (i64::from(height) * i64::from(small) / i64::from(width.max(1))) as i32;
    gdi_frame(small, small_height, |context| {
        // SAFETY: Return the desktop device context immediately after use.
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

/// Reuse the latest converted frame until the source changes.
#[derive(Default)]
struct Latest {
    frame: Option<(NativeVideoSource, Arc<VideoFrame<I420Buffer>>)>,
    sequence: u64,
    sent: Option<Instant>,
}

type Started = Box<dyn FnOnce(NativeVideoSource, Arc<str>) + Send>;
type Shared = Arc<Mutex<Latest>>;

/// Per-frame state for the Windows capture thread.
struct Flags {
    runtime: tokio::runtime::Handle,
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
    /// Also used by `flush`; the handler mutex keeps the immediate context on one thread at a time.
    device_context: ID3D11DeviceContext,
    /// The last frame skipped by the rate limit, kept on the GPU. It is unsent while `pending`.
    skipped: Option<StagingTexture>,
    pending: bool,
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
            device_context: context.device_context,
            skipped: None,
            pending: false,
        })
    }

    fn on_frame_arrived(
        &mut self,
        frame: &mut CapturedFrame,
        _: InternalCaptureControl,
    ) -> Result<(), Failure> {
        let size = (frame.width() & !1, frame.height() & !1);
        if size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        if self.early() {
            return self.keep(frame.device(), frame.as_raw_texture(), *frame.desc());
        }
        let mut buffer = frame.buffer().map_err(failure)?;
        let stride = buffer.row_pitch();
        self.send(buffer.as_raw_buffer(), stride, size);
        Ok(())
    }

    fn on_closed(&mut self) -> Result<(), Failure> {
        self.flags.closed.store(true, Ordering::Relaxed);
        Ok(())
    }
}

impl Handler {
    /// Displays running at 120 Hz or faster can produce more frames than we send.
    fn early(&self) -> bool {
        Instant::now() + Duration::from_secs(1) / FPS / 4 < self.due
    }

    /// Keep a frame that exceeds the frame rate. Copying it on the GPU avoids reading back skipped frames.
    fn keep(
        &mut self,
        device: &ID3D11Device,
        texture: &ID3D11Texture2D,
        desc: D3D11_TEXTURE2D_DESC,
    ) -> Result<(), Failure> {
        // Reallocate the texture only on a window resize.
        let staging = match self.skipped.take() {
            Some(staging) if (staging.desc().Width, staging.desc().Height) == (desc.Width, desc.Height) => {
                staging
            }
            _ => StagingTexture::new(device, desc.Width, desc.Height, desc.Format).map_err(failure)?,
        };
        // SAFETY: Both textures belong to `device` and have the same size and format. Flushing submits the
        // copy before the frame pool reuses the source.
        unsafe {
            self.device_context.CopyResource(staging.texture(), texture);
            self.device_context.Flush();
        }
        self.skipped = Some(staging);
        self.pending = true;
        Ok(())
    }

    /// Send the kept frame once due. A source that stops changing produces no further frames.
    fn flush(&mut self) -> Result<(), Failure> {
        if !self.pending || self.early() {
            return Ok(());
        }
        let Some(staging) = self.skipped.take() else {
            return Ok(());
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: A staging texture is CPU-readable and `mapped` is a valid output.
        unsafe { self.device_context.Map(staging.texture(), 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }
            .map_err(failure)?;
        let desc = staging.desc();
        let size = (desc.Width & !1, desc.Height & !1);
        let length = mapped.RowPitch as usize * size.1 as usize;
        // SAFETY: The mapping holds `RowPitch` bytes for each row until `Unmap`.
        let data = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), length) };
        self.send(data, mapped.RowPitch, size);
        // SAFETY: This unmaps the subresource mapped above, after the last use of `data`.
        unsafe { self.device_context.Unmap(staging.texture(), 0) };
        self.skipped = Some(staging);
        Ok(())
    }

    fn send(&mut self, data: &[u8], stride: u32, size: (u32, u32)) {
        // A newer frame replaces any kept one.
        self.pending = false;
        self.due = (self.due + Duration::from_secs(1) / FPS).max(Instant::now());
        // Reallocate the buffer only on a window resize.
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
        latest.frame = Some((source.clone(), Arc::new(video)));
        latest.sequence = latest.sequence.wrapping_add(1);
        latest.sent = Some(Instant::now());
    }
}

/// Capture until the handle is dropped. Call `started` with the publishing source on the first frame. Call
/// `ended` if the window closes or a display is removed. Never restart capture automatically.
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
    // A system prompt may outlive the selected window or the call. Validate the source afterwards.
    let border = capture_border(stop);
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let latest = Shared::default();
    let closed = Arc::new(AtomicBool::new(false));
    let flags = |title: Arc<str>| Flags {
        runtime,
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
            Handler::start_free_threaded(settings(window, flags(title), border)?)
        }
        ShareSourceKind::Screen => {
            let monitors = Monitor::enumerate().map_err(failure)?;
            let index = monitors
                .iter()
                .position(|monitor| monitor.as_raw_hmonitor() as u64 == chosen.id)
                .ok_or_else(gone)?;
            Handler::start_free_threaded(settings(
                monitors[index],
                flags((index + 1).to_string().into()),
                border,
            )?)
        }
    }
    .map_err(failure)?;

    let handler = control.callback();
    let began = Instant::now();
    let mut shown = None;
    let mut due = began;
    let result = loop {
        due = (due + PREVIEW_PERIOD).max(Instant::now());
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        if stop.load(Ordering::Relaxed) {
            break Ok(());
        }
        // A close event may be missing. Ask Windows whether the window still exists.
        if closed.load(Ordering::Relaxed)
            || (chosen.kind == ShareSourceKind::Window && !window_exists(chosen.id))
        {
            break Err(Failure::new(FailureKind::ShareSourceClosed, "The shared source closed"));
        }
        if control.is_finished() {
            // The capture thread's own error explains why it ended.
            return Err(match control.wait() {
                Err(CaptureControlError::GraphicsCaptureApiError(
                    GraphicsCaptureApiError::FrameHandlerError(error),
                )) => error,
                Err(error) => failure(error),
                Ok(()) => failure("Capture stopped"),
            });
        }
        let flushed = handler.lock().flush();
        if let Err(error) = flushed {
            break Err(error);
        }
        // A static source produces no new frames. Resend one for late subscribers.
        let mut last = latest.lock().unwrap_or_else(PoisonError::into_inner);
        let Latest { frame, sent, sequence } = &mut *last;
        match (frame.as_mut(), sent) {
            (Some((source, frame)), Some(sent)) if sent.elapsed() >= Duration::from_millis(500) => {
                if let Some(frame) = Arc::get_mut(frame) {
                    frame.timestamp_us += sent.elapsed().as_micros() as i64;
                    source.capture_frame(frame);
                    *sent = Instant::now();
                }
            }
            (None, _) if began.elapsed() > Duration::from_secs(10) => {
                break Err(failure("The source did not provide a frame"));
            }
            _ => {}
        }
        // Publication can finish after a static window's only frame. Reuse the outgoing frame without
        // copying or converting on the capture thread.
        let captured = frame.as_ref().map(|(_, video)| (*sequence, Arc::clone(video)));
        drop(last);
        let track = preview.lock().unwrap_or_else(PoisonError::into_inner).clone();
        if let (Some(track), Some((sequence, video))) = (track, captured)
            && shown.as_ref().is_none_or(|(id, seq)| *id != track || *seq != sequence)
            && frames.preview_needed(&track)
        {
            frames.publish_video(&track, &video.buffer);
            shown = Some((track, sequence));
        }
    };
    if let Err(error) = control.stop() {
        log::warn!(error:? = error; "Could not stop screen capture");
    }
    result
}

fn border_for(permission: Option<Access>) -> DrawBorderSettings {
    match permission {
        Some(Access::Allowed) => DrawBorderSettings::WithoutBorder,
        _ => DrawBorderSettings::Default,
    }
}

/// Only the worker started by an explicit share action may request access. Windows can
/// require a border even when this application does not (for example, another capturer).
fn capture_border(stop: &AtomicBool) -> DrawBorderSettings {
    // Leave WinRT activation to windows-rs, which retains the MTA backing its cached
    // factories. A short-lived apartment here can tear it down before capture starts.
    if stop.load(Ordering::Relaxed) || !GraphicsCaptureApi::is_border_settings_supported().unwrap_or(false) {
        return DrawBorderSettings::Default;
    }
    if cfg!(test) || cfg!(debug_assertions) && std::env::var_os("SALVE_TEST_CAPTURE").is_some() {
        // Automated tests may only check existing permission. Never trigger a consent prompt.
        let access = AppCapability::Create(&HSTRING::from("graphicsCaptureWithoutBorder"))
            .and_then(|capability| capability.CheckAccess());
        return border_for(access.ok());
    }
    let Ok(request) = GraphicsCaptureAccess::RequestAccessAsync(GraphicsCaptureAccessKind::Borderless) else {
        return DrawBorderSettings::Default;
    };
    let (sender, receiver) = mpsc::sync_channel(1);
    if request
        .when(move |result| {
            let _ = sender.send(result.ok());
        })
        .is_err()
    {
        return DrawBorderSettings::Default;
    }
    let began = Instant::now();
    loop {
        match receiver.recv_timeout(Duration::from_millis(25)) {
            Ok(permission) => return border_for(permission),
            Err(mpsc::RecvTimeoutError::Disconnected) => return DrawBorderSettings::Default,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if stop.load(Ordering::Relaxed) || began.elapsed() >= Duration::from_secs(30) {
            let _ = request.Cancel();
            return DrawBorderSettings::Default;
        }
    }
}

fn settings<T: TryInto<GraphicsCaptureItemType>>(
    item: T,
    flags: Flags,
    border: DrawBorderSettings,
) -> Result<Settings<Flags, T>, Failure> {
    let interval = if GraphicsCaptureApi::is_minimum_update_interval_supported().map_err(failure)? {
        MinimumUpdateIntervalSettings::Custom(Duration::from_millis(15))
    } else {
        MinimumUpdateIntervalSettings::Default
    };
    Ok(Settings::new(
        item,
        CursorCaptureSettings::WithCursor,
        border,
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
    use windows::Win32::Graphics::{
        Direct3D::D3D_DRIVER_TYPE_WARP,
        Direct3D11::{D3D11_SDK_VERSION, D3D11CreateDevice},
        Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
    };

    #[test]
    fn the_capture_border_is_optional_only_with_windows_permission() {
        assert_eq!(border_for(Some(Access::Allowed)), DrawBorderSettings::WithoutBorder);
        for denied in [
            None,
            Some(Access::DeniedByUser),
            Some(Access::DeniedBySystem),
            Some(Access::NotDeclaredByApp),
            Some(Access::UserPromptRequired),
            Some(Access(100)),
        ] {
            assert_eq!(border_for(denied), DrawBorderSettings::Default);
        }
        assert_eq!(capture_border(&AtomicBool::new(true)), DrawBorderSettings::Default);
    }

    /// Captures a real display. Run manually with `--ignored --nocapture`. No frames are saved.
    #[test]
    #[ignore = "requires a desktop with open windows"]
    fn every_source_has_a_thumbnail() {
        for source in sources().expect("Capture source list") {
            let started = Instant::now();
            let size = thumbnail(&source.id).map(|frame| (frame.width, frame.height));
            println!("{:?} {size:?} {:?}", source.kind, started.elapsed());
        }
    }

    /// Exercises the Windows capture API without a homeserver or a real desktop capture.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "requires Windows Graphics Capture and a desktop"]
    async fn preview_changes_at_source_resolution() {
        use super::super::video::Output;
        use salve_api::{TrackId, VideoOutput};
        use std::{
            os::windows::process::CommandExt,
            process::{Child, Command},
        };

        struct TestWindow(Child);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let script = concat!(env!("CARGO_MANIFEST_DIR"), "/../salve-core/tests/calls/window.ps1");
        let title = format!("salve-preview-test-{}", std::process::id());
        let window = TestWindow(
            Command::new("powershell.exe")
                .args([
                    "-NoProfile",
                    "-ExecutionPolicy",
                    "Bypass",
                    "-File",
                    script,
                    "-Title",
                    &title,
                    "-OwnerId",
                    &std::process::id().to_string(),
                ])
                .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
                .spawn()
                .unwrap(),
        );
        let began = Instant::now();
        let chosen = loop {
            if let Some(entry) = fixture_window(&title) {
                let chosen = Chosen::parse(&entry.id).unwrap();
                assert!(matches!(chosen.kind, ShareSourceKind::Window));
                assert_eq!(window_process(chosen.id), Some(window.0.id()));
                assert!(thumbnail(&entry.id).is_some());
                break chosen;
            }
            assert!(began.elapsed() < Duration::from_secs(12), "no synthetic window");
            tokio::time::sleep(Duration::from_millis(200)).await;
        };
        eprintln!(
            "Windows capture border selection (without a prompt): {:?}",
            capture_border(&AtomicBool::new(false))
        );
        let id = TrackId::new("test-preview");
        let frames = Arc::new(Frames::default());
        let output = Output(Arc::clone(&frames));
        let preview = Preview::default();
        let capture =
            start(chosen, Arc::clone(&frames), Arc::clone(&preview), |_, _| {}, |err| eprintln!("{err}"))
                .unwrap();
        // Starting the publication can take longer than the first draw.
        tokio::time::sleep(Duration::from_millis(450)).await;
        frames.open(id.clone());
        *preview.lock().unwrap() = Some(id.clone());
        let start = Instant::now();
        let mut samples = 0;
        let mut previous = None;
        let mut colors = (u8::MAX, u8::MIN);
        let mut size = (0, 0);
        while start.elapsed() < Duration::from_secs(4) {
            tokio::time::sleep(Duration::from_millis(16)).await;
            if let Some(frame) = output.latest_frame(&id)
                && previous != Some(frame.sequence)
            {
                previous = Some(frame.sequence);
                let pos = (frame.width * (frame.height / 2) + frame.width * 3 / 4) as usize * 4;
                let center = pos - frame.width as usize;
                let [b, g, r, ..] = frame.bgra[center..] else { panic!("truncated preview") };
                if b < 210 || g > 40 || r < 210 || frame.bgra[pos + 1] < 210 {
                    continue; // Do not count black frames or unpainted content as animation.
                }
                let blue = frame.bgra[pos];
                colors = (colors.0.min(blue), colors.1.max(blue));
                size = (frame.width, frame.height);
                samples += 1;
            }
        }
        drop(capture);
        eprintln!("Preview {size:?}, {samples} new frames in 4 seconds, blue range {colors:?}");
        assert!(size.0 >= 1200 && size.1 >= 690);
        assert!(samples >= 12 && colors.0 < 40 && colors.1 > 210);
    }

    /// A WARP device, which also exists on machines without a GPU.
    fn software_device() -> (ID3D11Device, ID3D11DeviceContext) {
        let (mut device, mut context) = (None, None);
        // SAFETY: WARP takes no adapter or software module, and both outputs are valid.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                Default::default(),
                Default::default(),
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .unwrap();
        (device.unwrap(), context.unwrap())
    }

    #[test]
    fn a_frame_skipped_by_the_rate_limit_is_sent_once_due() {
        let (device, device_context) = software_device();
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let latest = Shared::default();
        let now = Instant::now();
        let flags = Flags {
            runtime: runtime.handle().clone(),
            title: Arc::from(""),
            started: Box::new(|_, _| {}),
            latest: Arc::clone(&latest),
            closed: Arc::default(),
        };
        let mut handler = Handler {
            flags,
            started: None,
            source: None,
            full: None,
            clock: now,
            due: now,
            device_context,
            skipped: None,
            pending: false,
        };
        let sequence = || latest.lock().unwrap().sequence;
        let frame = StagingTexture::new(&device, 16, 16, DXGI_FORMAT_B8G8R8A8_UNORM).unwrap();
        handler.send(&[0; 16 * 16 * 4], 64, (16, 16));
        handler.due = Instant::now() + Duration::from_secs(60);
        handler.keep(&device, frame.texture(), frame.desc()).unwrap();
        handler.flush().unwrap();
        assert_eq!(sequence(), 1);
        handler.due = Instant::now();
        handler.flush().unwrap();
        handler.flush().unwrap();
        assert_eq!(sequence(), 2);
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
