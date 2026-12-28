//! Capture and play via WASAPI with libwebrtc echo cancellation. A separate mixer provides per-participant
//! volume controls unavailable in the libwebrtc audio module.

use super::{
    loopback,
    mixer::{BLOCK, Mixer},
    processing::SharedApm,
    voice::Meter,
};
use libwebrtc::{audio_frame::AudioFrame, audio_source::native::NativeAudioSource};
use salve_api::{Failure, FailureKind, MediaDevice, MediaDeviceId};
use std::{
    borrow::Cow,
    collections::VecDeque,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use wasapi::{Device, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

pub(super) const RATE: u32 = 48_000;

pub(super) type SharedMixer = Arc<Mutex<Mixer>>;

/// Run the worker thread until its handle is dropped.
pub(super) struct Worker {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub(super) fn spawn(name: &str, run: impl FnOnce(&AtomicBool) + Send + 'static) -> Result<Self, Failure> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || run(&flag))
            .map_err(|error| Failure::new(FailureKind::Unexpected, error.to_string()))?;
        Ok(Self { stop, thread: Some(thread) })
    }

    /// Ask the thread to stop without waiting for it.
    fn detach(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.thread = None;
    }
}

/// Wait for a capture worker to open its device and report the outcome. A driver call can hang and the
/// thread only sees the stop flag afterwards, so a worker that times out is left behind instead of joined.
fn wait_for_open<T>(
    worker: Worker,
    opened: &mpsc::Receiver<Result<T, Failure>>,
    limit: Duration,
    timed_out: Failure,
) -> Result<(Worker, T), Failure> {
    match opened.recv_timeout(limit) {
        Ok(result) => result.map(|value| (worker, value)),
        Err(_) => {
            worker.detach();
            Err(timed_out)
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::error!("A media thread panicked");
        }
    }
}

fn failure(error: wasapi::WasapiError) -> Failure {
    let detail = error.to_string();
    let denied = detail.contains("0x80070005");
    let kind = if denied { FailureKind::MicrophoneDenied } else { FailureKind::DeviceNotFound };
    Failure::new(kind, detail)
}

fn enumerator() -> Result<DeviceEnumerator, Failure> {
    // Repeated initialization on this thread is safe.
    let _ = wasapi::initialize_mta();
    DeviceEnumerator::new().map_err(failure)
}

/// List active devices in one direction. Continue listing if a device fails.
pub(super) fn devices(direction: Direction) -> Result<Vec<MediaDevice>, Failure> {
    let collection = enumerator()?.get_device_collection(direction).map_err(failure)?;
    let count = collection.get_nbr_devices().map_err(failure)?;
    let devices = (0..count).filter_map(|index| {
        let device = collection.get_device_at_index(index).ok()?;
        Some(MediaDevice {
            id: MediaDeviceId::new(device.get_id().ok()?),
            name: device.get_friendlyname().ok()?.into(),
        })
    });
    Ok(devices.collect())
}

pub(super) fn default_device_id(direction: Direction) -> Option<String> {
    enumerator().ok()?.get_default_device(direction).ok()?.get_id().ok()
}

/// Prefer the selected device. If it disappeared, return the default and report the substitution.
fn open(direction: Direction, wanted: Option<&MediaDeviceId>) -> Result<(Device, bool), Failure> {
    let enumerator = enumerator()?;
    if let Some(id) = wanted
        && let Ok(device) = enumerator.get_device(id.as_str())
        && device.get_state().is_ok_and(|state| state == wasapi::DeviceState::Active)
    {
        return Ok((device, false));
    }
    let device = enumerator.get_default_device(direction).map_err(failure)?;
    Ok((device, wanted.is_some()))
}

/// Invalidate active captures and queued starts synchronously, even while the
/// engine actor is waiting for a track publication or a device to open.
#[derive(Default)]
pub(super) struct MicGate(Arc<AtomicU64>);

#[derive(Clone)]
pub(super) struct MicPermit {
    epoch: Arc<AtomicU64>,
    expected: u64,
}

impl MicGate {
    pub(super) fn permit(&self) -> MicPermit {
        MicPermit { epoch: Arc::clone(&self.0), expected: self.0.load(Ordering::Acquire) }
    }

    pub(super) fn mute(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }
}

impl MicPermit {
    pub(super) fn active(&self) -> bool {
        self.epoch.load(Ordering::Acquire) == self.expected
    }
}

#[test]
fn a_stuck_driver_does_not_outlast_the_open_timeout() {
    let (release, stuck) = mpsc::channel::<()>();
    let worker = Worker::spawn("test-stuck", move |_| {
        let _ = stuck.recv_timeout(Duration::from_secs(30));
    })
    .unwrap();
    let (_ready, opened) = mpsc::channel::<Result<(), Failure>>();
    let timed_out = Failure::new(FailureKind::DeviceNotFound, "test");
    let began = Instant::now();
    let result = wait_for_open(worker, &opened, Duration::from_millis(10), timed_out.clone());
    assert_eq!(result.err(), Some(timed_out));
    assert!(began.elapsed() < Duration::from_secs(10));
    drop(release);
}

#[test]
fn releasing_the_microphone_invalidates_queued_and_active_captures() {
    let gate = MicGate::default();
    let capturing = gate.permit();
    let queued = gate.permit();
    assert!(capturing.active());
    gate.mute();
    let pressed_again = gate.permit();
    assert!(!capturing.active());
    assert!(!queued.active());
    assert!(pressed_again.active());
    gate.mute();
    assert!(!pressed_again.active());
}

pub(super) enum MicEvent {
    Lost(Failure),
    Activity(bool),
    FiltersUnavailable,
}

/// Capture echo-canceled 10 ms microphone blocks on a worker thread and pass them to `source`.
///
/// Wait for opening to report access errors directly. The second return value is true if the selected
/// device was missing and the default took its place.
pub(super) fn microphone(
    permit: MicPermit,
    wanted: Option<MediaDeviceId>,
    source: NativeAudioSource,
    apm: SharedApm,
    runtime: tokio::runtime::Handle,
    emit: impl Fn(MicEvent) + Send + 'static,
) -> Result<(Worker, bool), Failure> {
    let (ready, opened) = mpsc::channel();
    let worker = Worker::spawn("salve-mic", move |stop| {
        let mut meter = Meter::default();
        let mut speech = super::processing::SpeechFilter::default();
        let mut warned = false;
        let result = capture(wanted.as_ref(), stop, &permit, &ready, |input| {
            if !permit.active() {
                return;
            }
            let Some((block, delay_ms)) = input else {
                if let Some(active) = meter.observe(&[], Instant::now()) {
                    emit(MicEvent::Activity(active));
                }
                return;
            };
            let (result, suppress) = {
                let mut processor = apm.lock().unwrap_or_else(PoisonError::into_inner);
                (processor.capture(block, delay_ms), processor.suppression_enabled())
            };
            speech.process(block, suppress);
            if let Err(error) = result
                && !warned
            {
                log::warn!(error:? = error; "Microphone processing failed");
                warned = true;
                emit(MicEvent::FiltersUnavailable);
            }
            if let Some(active) = meter.observe(block, Instant::now()) {
                emit(MicEvent::Activity(active));
            }
            let frame = AudioFrame {
                data: Cow::Borrowed(block),
                sample_rate: RATE,
                num_channels: 1,
                samples_per_channel: RATE / 100,
            };
            if permit.active()
                && let Err(error) = runtime.block_on(source.capture_frame(&frame))
            {
                log::warn!(error:? = error; "Could not transmit microphone audio");
            }
        });
        if let Err(error) = result {
            // Route opening errors to the waiting caller and subsequent errors to the engine.
            if ready.send(Err(error.clone())).is_err() {
                emit(MicEvent::Lost(error));
            }
        }
    })?;
    let timed_out = Failure::new(FailureKind::DeviceNotFound, "Microphone timed out");
    wait_for_open(worker, &opened, Duration::from_secs(10), timed_out)
}

/// Both WASAPI timestamps use 100 ns units on the performance counter clock. If the device
/// doesn't provide a reliable timestamp, estimate age from the number of samples in the queue.
fn capture_delay(first: Option<u64>, now: Option<u64>, waiting: usize) -> i32 {
    let estimate = waiting as u64 / u64::from(RATE / 1000);
    first
        .zip(now)
        .and_then(|(start, end)| end.checked_sub(start))
        .map(|ticks| ticks / 10_000)
        .filter(|ms| (1..=500).contains(ms))
        .unwrap_or(estimate)
        .min(500) as i32
}

#[test]
fn audio_delay_falls_back_to_the_queue_for_missing_or_stale_timestamps() {
    assert_eq!(capture_delay(Some(100_000), Some(370_000), 480), 27);
    for stamp in [None, Some(0), Some(380_000), Some(u64::MAX)] {
        assert_eq!(capture_delay(Some(380_000), stamp, 960), 20);
    }
}

fn capture(
    wanted: Option<&MediaDeviceId>,
    stop: &AtomicBool,
    permit: &MicPermit,
    ready: &mpsc::Sender<Result<bool, Failure>>,
    mut sink: impl FnMut(Option<(&mut [i16; BLOCK / 2], i32)>),
) -> Result<(), Failure> {
    let (device, fallback) = open(Direction::Capture, wanted)?;
    let mut client = device.get_iaudioclient().map_err(failure)?;
    let format = WaveFormat::new(16, 16, SampleType::Int, RATE as usize, 1, None);
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 0 };
    client.initialize_client(&format, Direction::Capture, mode, None).map_err(failure)?;
    let event = client.set_get_eventhandle().map_err(failure)?;
    let capture = client.get_audiocaptureclient().map_err(failure)?;
    let clock = client.get_audioclock().ok();
    client.start_stream().map_err(failure)?;
    // The caller may cancel, in which case the worker stops shortly.
    let _ = ready.send(Ok(fallback));
    let mut bytes = VecDeque::with_capacity(BLOCK * 4);
    let mut first = None;
    let mut block = [0_i16; BLOCK / 2];
    while permit.active() && !stop.load(Ordering::Relaxed) {
        // Silence produces no packets. Use the timeout to check the stop flag.
        let _ = event.wait_for_event(100);
        while capture.get_next_packet_size().map_err(failure)?.unwrap_or(0) > 0 {
            let queued = bytes.len() / 2;
            let packet = capture.read_from_device_to_deque(&mut bytes).map_err(failure)?;
            if bytes.len() > queued * 2 {
                first = (!packet.flags.timestamp_error && packet.timestamp > 0)
                    .then(|| packet.timestamp.saturating_sub(queued as u64 * 10_000_000 / u64::from(RATE)));
            }
        }
        if bytes.len() < block.len() * 2 {
            sink(None);
        }
        while bytes.len() >= block.len() * 2 {
            let now = clock.as_ref().and_then(|c| c.get_position().ok()).map(|(_, t)| t);
            let delay = capture_delay(first, now, bytes.len() / 2);
            for sample in &mut block {
                let low = bytes.pop_front().unwrap_or(0);
                *sample = i16::from_le_bytes([low, bytes.pop_front().unwrap_or(0)]);
            }
            sink(Some((&mut block, delay)));
            first = first.map(|t| t.saturating_add(100_000));
        }
    }
    client.stop_stream().map_err(failure)
}

/// Capture shared program audio. Wait for the stream to start to report errors, and pass later ones to
/// `lost`.
pub(super) fn share_audio(
    target: loopback::Target,
    source: NativeAudioSource,
    runtime: tokio::runtime::Handle,
    lost: impl FnOnce(Failure) + Send + 'static,
) -> Result<Worker, Failure> {
    let (ready, opened) = mpsc::channel();
    let worker = Worker::spawn("salve-loopback", move |stop| {
        let client = match loopback::Loopback::open(target) {
            Ok(client) => client,
            Err(error) => {
                let _ = ready.send(Err(error));
                return;
            }
        };
        let mut started = false;
        let on_start = || {
            started = true;
            // The caller may have given up, in which case the worker stops shortly.
            let _ = ready.send(Ok(()));
        };
        let result = client.run(stop, on_start, |block| {
            let frame = AudioFrame {
                data: Cow::Borrowed(block),
                sample_rate: RATE,
                num_channels: 2,
                samples_per_channel: RATE / 100,
            };
            if let Err(error) = runtime.block_on(source.capture_frame(&frame)) {
                log::warn!(error:? = error; "Could not transmit screen audio");
            }
        });
        if let Err(error) = result {
            log::warn!(error:? = error; "Screen audio capture failed");
            if started {
                lost(error);
            } else {
                let _ = ready.send(Err(error));
            }
        }
    })?;
    let timed_out = Failure::new(FailureKind::CaptureDenied, "Audio loopback timed out");
    wait_for_open(worker, &opened, Duration::from_secs(5), timed_out).map(|(worker, ())| worker)
}

/// Play mixed audio until the handle drops. Discard audio if no output device is available.
pub(super) fn speaker(
    wanted: Option<MediaDeviceId>,
    mixer: SharedMixer,
    apm: SharedApm,
    lost: impl FnOnce(Failure) + Send + 'static,
) -> Result<Worker, Failure> {
    Worker::spawn("salve-speaker", move |stop| {
        if let Err(error) = render(wanted.as_ref(), stop, &mixer, &apm) {
            lost(error);
        }
    })
}

fn render(
    wanted: Option<&MediaDeviceId>,
    stop: &AtomicBool,
    mixer: &SharedMixer,
    apm: &SharedApm,
) -> Result<(), Failure> {
    let (device, _) = open(Direction::Render, wanted)?;
    let mut client = device.get_iaudioclient().map_err(failure)?;
    let format = WaveFormat::new(16, 16, SampleType::Int, RATE as usize, 2, None);
    // A 40 ms buffer provides headroom against underruns.
    let mode = StreamMode::EventsShared { autoconvert: true, buffer_duration_hns: 400_000 };
    client.initialize_client(&format, Direction::Render, mode, None).map_err(failure)?;
    let event = client.set_get_eventhandle().map_err(failure)?;
    let render = client.get_audiorenderclient().map_err(failure)?;
    let capacity = client.get_buffer_size().map_err(failure)?;
    client.start_stream().map_err(failure)?;
    let mut mix = [0_i16; BLOCK];
    let mut bytes = [0_u8; BLOCK * 2];
    while !stop.load(Ordering::Relaxed) {
        loop {
            let queued = client.get_current_padding().map_err(failure)?;
            if capacity.saturating_sub(queued) < (BLOCK / 2) as u32 {
                break;
            }
            mixer.lock().unwrap_or_else(PoisonError::into_inner).mix(&mut mix);
            for (pair, sample) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(mix) {
                *pair = sample.to_le_bytes();
            }
            render.write_to_device(&bytes, None).map_err(failure)?;
            // Feed the outgoing playback samples to the echo canceller as the reference.
            if let Err(error) = apm.lock().unwrap_or_else(PoisonError::into_inner).playback(&mut mix, queued)
            {
                log::warn!(error:? = error; "Echo reference failed");
            }
        }
        let _ = event.wait_for_event(100);
    }
    client.stop_stream().map_err(failure)
}
