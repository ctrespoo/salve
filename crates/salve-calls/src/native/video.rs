use futures_util::StreamExt;
use libwebrtc::{
    native::yuv_helper, video_frame::VideoBuffer, video_stream::native::NativeVideoStream,
    video_track::RtcVideoTrack,
};
use salve_api::{Frame, Rect, TrackId, VideoMethod, VideoOutput};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
};

/// Último quadro de cada faixa de vídeo aberta. Quadros nunca se acumulam.
#[derive(Default)]
pub(super) struct Frames {
    latest: Mutex<HashMap<TrackId, Option<Frame>>>,
    sequence: AtomicU64,
}

impl Frames {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<TrackId, Option<Frame>>> {
        self.latest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Passa a aceitar quadros da faixa. Depois de [`Frames::remove`], um quadro atrasado é ignorado.
    pub(super) fn open(&self, track: TrackId) {
        self.lock().entry(track).or_default();
    }

    /// `fill` recebe o buffer BGRA já alocado, sem cópia intermediária.
    pub(super) fn publish(&self, track: &TrackId, width: u32, height: u32, fill: impl FnOnce(&mut [u8])) {
        let mut bgra: Arc<[u8]> = std::iter::repeat_n(0, width as usize * height as usize * 4).collect();
        let Some(pixels) = Arc::get_mut(&mut bgra) else { return };
        fill(pixels);
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        let frame = Frame { width, height, bgra, sequence };
        if let Some(slot) = self.lock().get_mut(track) {
            *slot = Some(frame);
        }
    }

    pub(super) fn remove(&self, track: &TrackId) {
        self.lock().remove(track);
    }

    pub(super) fn clear(&self) {
        self.lock().clear();
    }
}

pub(super) struct Output(pub(super) Arc<Frames>);

impl VideoOutput for Output {
    fn method(&self) -> VideoMethod {
        VideoMethod::Frames
    }

    fn latest_frame(&self, track: &TrackId) -> Option<Frame> {
        self.0.lock().get(track)?.clone()
    }

    fn size(&self, track: &TrackId) -> Option<(u32, u32)> {
        self.latest_frame(track).map(|frame| (frame.width, frame.height))
    }

    fn place(&self, _: &TrackId, _: Option<Rect>, _: Rect, _: f32, _: &[Rect]) {}
}

/// Converte os quadros de uma faixa remota até ela acabar ou a tarefa ser abortada.
pub(super) async fn receive(track: RtcVideoTrack, id: TrackId, frames: Arc<Frames>) {
    let mut stream = NativeVideoStream::new(track);
    while let Some(frame) = stream.next().await {
        let i420 = frame.buffer.to_i420();
        let (width, height) = (i420.width(), i420.height());
        let (stride_y, stride_u, stride_v) = i420.strides();
        let (y, u, v) = i420.data();
        frames.publish(&id, width, height, |bgra| {
            // "ARGB" do libyuv é B, G, R, A na memória.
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
}
