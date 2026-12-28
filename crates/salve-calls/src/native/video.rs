use futures_util::StreamExt;
use libwebrtc::{
    native::yuv_helper,
    video_frame::{I420Buffer, VideoBuffer},
    video_stream::native::NativeVideoStream,
    video_track::RtcVideoTrack,
};
use salve_api::{Frame, Rect, TrackId, VideoMethod, VideoOutput};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

/// Latest frame per open video track. Never queue stale frames.
#[derive(Default)]
pub(super) struct Frames {
    latest: Mutex<HashMap<TrackId, Slot>>,
    sequence: AtomicU64,
}

#[derive(Default)]
struct Slot {
    current: Option<Frame>,
    spare: Option<Arc<[u8]>>,
    requested: Option<Instant>,
}

impl Frames {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<TrackId, Slot>> {
        self.latest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Accept frames from this track. Ignore late arrivals after [`Frames::remove`].
    pub(super) fn open(&self, track: TrackId) {
        self.lock().entry(track).or_default();
    }

    /// Pass the preallocated BGRA buffer directly to `fill`.
    pub(super) fn publish(&self, track: &TrackId, width: u32, height: u32, fill: impl FnOnce(&mut [u8])) {
        let size = width as usize * height as usize * 4;
        let spare = {
            let mut tracks = self.lock();
            let Some(slot) = tracks.get_mut(track) else { return };
            slot.spare.take()
        };
        // Keep two buffers per track so consumers can finish reading the previous one.
        let mut bgra = spare
            .filter(|p| p.len() == size && Arc::strong_count(p) == 1)
            .unwrap_or_else(|| std::iter::repeat_n(0, size).collect());
        fill(Arc::make_mut(&mut bgra));
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed) + 1;
        let frame = Frame { width, height, bgra, sequence };
        if let Some(slot) = self.lock().get_mut(track) {
            slot.spare = slot.current.replace(frame).map(|old| old.bgra);
        }
    }

    /// The first frame also signals track readiness.
    pub(super) fn preview_needed(&self, track: &TrackId) -> bool {
        self.lock().get(track).is_some_and(|slot| {
            slot.current.is_none()
                || slot.requested.is_some_and(|last| last.elapsed() < Duration::from_millis(300))
        })
    }

    pub(super) fn publish_video(&self, id: &TrackId, i420: &I420Buffer) {
        let (width, height) = (i420.width(), i420.height());
        let (stride_y, stride_u, stride_v) = i420.strides();
        let (y, u, v) = i420.data();
        self.publish(id, width, height, |bgra| {
            // In memory, libyuv ARGB uses the byte order B, G, R, A.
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
        let mut tracks = self.0.lock();
        let slot = tracks.get_mut(track)?;
        slot.requested = Some(Instant::now());
        slot.current.clone()
    }

    fn size(&self, track: &TrackId) -> Option<(u32, u32)> {
        self.latest_frame(track).map(|frame| (frame.width, frame.height))
    }

    fn place(&self, _: &TrackId, _: Option<Rect>, _: Rect, _: f32, _: &[Rect]) {}
}

/// Convert remote track frames until the track ends or the task is aborted.
pub(super) async fn receive(track: RtcVideoTrack, id: TrackId, frames: Arc<Frames>) {
    let mut stream = NativeVideoStream::new(track);
    while let Some(frame) = stream.next().await {
        frames.publish_video(&id, &frame.buffer.to_i420());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_reader_resize_and_close_do_not_corrupt_frames() {
        let frames = Arc::new(Frames::default());
        let output = Output(Arc::clone(&frames));
        let id = TrackId::new("screen");
        frames.open(id.clone());
        assert!(frames.preview_needed(&id));
        frames.publish(&id, 2, 2, |p| p.fill(1));
        assert!(!frames.preview_needed(&id));
        let first = output.latest_frame(&id).unwrap();
        assert!(frames.preview_needed(&id));
        for i in 2..6 {
            frames.publish(&id, 2, 2, |p| p.fill(i));
        }
        assert_eq!(&*first.bgra, &[1; 16]);
        assert_eq!(&*output.latest_frame(&id).unwrap().bgra, &[5; 16]);
        frames.publish(&id, 4, 2, |p| p.fill(6));
        assert_eq!(output.size(&id), Some((4, 2)));
        frames.remove(&id);
        frames.publish(&id, 4, 2, |_| panic!("Track ended"));
        assert!(output.latest_frame(&id).is_none());
    }

    #[test]
    fn preview_uses_the_full_transmitted_image() {
        let frames = Arc::new(Frames::default());
        let id = TrackId::new("screen");
        frames.open(id.clone());
        let mut image = I420Buffer::new(1920, 1080);
        let (y, u, v) = image.data_mut();
        y.fill(235);
        u.fill(128);
        v.fill(128);
        frames.publish_video(&id, &image);
        let frame = Output(frames).latest_frame(&id).unwrap();
        assert_eq!((frame.width, frame.height), (1920, 1080));
        assert_eq!(&frame.bgra[..4], &[255, 255, 255, 255]);
    }
}
