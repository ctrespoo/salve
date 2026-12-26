//! Câmera pelo Media Foundation. Só é aberta quando a pessoa liga a câmera.

use super::{audio::Worker, video::Frames};
use libwebrtc::{
    native::yuv_helper,
    video_frame::{I420Buffer, VideoFrame, VideoRotation},
    video_source::{VideoResolution, native::NativeVideoSource},
};
use nokhwa::{
    Camera,
    pixel_format::RgbAFormat,
    utils::{
        ApiBackend, CameraFormat, CameraIndex, CameraInfo, FrameFormat, RequestedFormat, RequestedFormatType,
        Resolution,
    },
};
use salve_api::{Failure, FailureKind, MediaDevice, MediaDeviceId, TrackId};
use std::{
    sync::{Arc, Mutex, PoisonError, atomic::Ordering},
    time::Instant,
};

/// A prévia local passa a existir depois que a faixa é publicada e recebe um nome.
pub(super) type Preview = Arc<Mutex<Option<TrackId>>>;

fn query() -> Result<Vec<CameraInfo>, Failure> {
    nokhwa::query(ApiBackend::MediaFoundation).map_err(|error| failure(&error.to_string()))
}

fn id(camera: &CameraInfo) -> MediaDeviceId {
    let link = camera.misc();
    MediaDeviceId::new(if link.is_empty() { camera.human_name() } else { link })
}

pub(super) fn devices() -> Result<Vec<MediaDevice>, Failure> {
    // O Media Foundation inicia o COM em outro modo que o áudio: precisa de um fio só dele.
    let list = || {
        Ok(query()?
            .iter()
            .map(|camera| MediaDevice { id: id(camera), name: camera.human_name().into() })
            .collect())
    };
    std::thread::spawn(list).join().map_err(|_| Failure::new(FailureKind::Unexpected, "lista de câmeras"))?
}

fn failure(detail: &str) -> Failure {
    let denied = detail.contains("0x80070005") || detail.contains("denied");
    let kind = if denied { FailureKind::CameraDenied } else { FailureKind::DeviceNotFound };
    Failure::new(kind, detail)
}

/// Perto de 720p a 30 quadros, no formato que a câmera oferecer.
fn open(index: &CameraIndex) -> Result<Camera, Failure> {
    let mut last = String::new();
    for format in [FrameFormat::MJPEG, FrameFormat::NV12, FrameFormat::YUYV] {
        let wanted = CameraFormat::new(Resolution::new(1280, 720), format, 30);
        let request = RequestedFormat::new::<RgbAFormat>(RequestedFormatType::Closest(wanted));
        match Camera::new(index.clone(), request).and_then(|mut camera| camera.open_stream().map(|()| camera))
        {
            Ok(camera) => return Ok(camera),
            Err(error) => last = error.to_string(),
        }
    }
    let request = RequestedFormat::new::<RgbAFormat>(RequestedFormatType::AbsoluteHighestResolution);
    Camera::new(index.clone(), request)
        .and_then(|mut camera| camera.open_stream().map(|()| camera))
        .map_err(|error| failure(&format!("{error}; {last}")))
}

fn index_of(wanted: Option<&MediaDeviceId>) -> Result<(CameraIndex, bool), Failure> {
    let cameras = query()?;
    let chosen = wanted.and_then(|wanted| cameras.iter().find(|camera| id(camera) == *wanted));
    let fallback = wanted.is_some() && chosen.is_none();
    let camera = chosen
        .or_else(|| cameras.first())
        .ok_or_else(|| Failure::new(FailureKind::DeviceNotFound, "nenhuma câmera"))?;
    Ok((camera.index().clone(), fallback))
}

/// Resposta da abertura: a fonte a publicar e se a câmera escolhida foi trocada pela padrão.
pub(super) type Opened = Result<(NativeVideoSource, bool), Failure>;

/// Abre a câmera em um fio. `opened` é chamado uma vez; `lost`, se ela parar depois.
pub(super) fn start(
    wanted: Option<MediaDeviceId>,
    frames: Arc<Frames>,
    preview: Preview,
    opened: impl FnOnce(Opened) + Send + 'static,
    lost: impl FnOnce(Failure) + Send + 'static,
) -> Result<Worker, Failure> {
    let runtime = tokio::runtime::Handle::current();
    Worker::spawn("salve-camera", move |stop| {
        // A fonte de vídeo do libwebrtc agenda tarefas no tokio.
        let _runtime = runtime.enter();
        let started = index_of(wanted.as_ref()).and_then(|(index, fallback)| Ok((open(&index)?, fallback)));
        let (mut camera, fallback) = match started {
            Ok(started) => started,
            Err(error) => return opened(Err(error)),
        };
        let size = camera.resolution();
        let resolution = VideoResolution { width: size.width(), height: size.height() };
        let source = NativeVideoSource::new(resolution, false);
        opened(Ok((source.clone(), fallback)));
        let clock = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let image = match camera.frame().and_then(|buffer| buffer.decode_image::<RgbAFormat>()) {
                Ok(image) => image,
                Err(error) => return lost(failure(&error.to_string())),
            };
            let (width, height) = (image.width() & !1, image.height() & !1);
            let mut i420 = I420Buffer::new(width, height);
            let (stride_y, stride_u, stride_v) = i420.strides();
            let (y, u, v) = i420.data_mut();
            // "ABGR" do libyuv é R, G, B, A na memória.
            yuv_helper::abgr_to_i420(
                image.as_raw(),
                image.width() * 4,
                y,
                stride_y,
                u,
                stride_u,
                v,
                stride_v,
                width as i32,
                height as i32,
            );
            if let Some(track) = preview.lock().unwrap_or_else(PoisonError::into_inner).clone() {
                let (y, u, v) = i420.data();
                frames.publish(&track, width, height, |bgra| {
                    yuv_helper::i420_to_argb(
                        y,
                        stride_y,
                        u,
                        stride_u,
                        v,
                        stride_v,
                        bgra,
                        width * 4,
                        width as i32,
                        height as i32,
                    );
                });
            }
            let mut frame = VideoFrame::new(VideoRotation::VideoRotation0, i420);
            frame.timestamp_us = clock.elapsed().as_micros() as i64;
            source.capture_frame(&frame);
        }
        if let Err(error) = camera.stop_stream() {
            log::warn!("ao fechar a câmera: {error}");
        }
    })
}
