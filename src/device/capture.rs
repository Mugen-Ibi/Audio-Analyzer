use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use cpal::{
    FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, StreamTrait},
};
use rtrb::Consumer;

use super::{
    Endpoint, Live,
    queue::{self, Packet},
    rolling::Rolling,
};
use crate::{Clip, Error, Result, Route, analysis::FftSize};

#[derive(Debug)]
pub struct CaptureResult {
    pub clip: Clip,
    pub route: Route,
    pub lost_frames: usize,
    pub interruptions: usize,
    /// A device failure after receiving audio still leaves a reviewable tail.
    pub warning: Option<String>,
}

#[derive(Default)]
struct Bus {
    stop: AtomicBool,
    lost: Arc<AtomicUsize>,
    latest: Mutex<Option<Arc<Live>>>,
}

/// A single stream, single owner. No reopening or implicit fallback to an
/// unrelated microphone. Stop is asynchronous; finish joins from outside the
/// audio worker (normally only once is_finished is true).
pub struct Capture {
    bus: Arc<Bus>,
    handle: Option<JoinHandle<Result<CaptureResult>>>,
}

impl Capture {
    pub fn start(endpoint: Endpoint, route: Route, size: FftSize) -> Result<Self> {
        let bus = Arc::<Bus>::default();
        let handler = bus.clone();
        let handle = thread::Builder::new()
            .name("sonde-input".into())
            .spawn(move || capture(endpoint, route, size, handler))?;
        Ok(Self {
            bus,
            handle: Some(handle),
        })
    }

    pub fn take_latest(&self) -> Option<Arc<Live>> {
        self.bus.latest.lock().ok()?.take()
    }

    pub fn request_stop(&self) {
        self.bus.stop.store(true, Ordering::Release);
    }

    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn finish(mut self) -> Result<CaptureResult> {
        self.request_stop();
        self.handle
            .take()
            .expect("single owner")
            .join()
            .map_err(|_| Error::Device("capture worker stopped unexpectedly".into()))?
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.request_stop();
    }
}

fn capture(
    endpoint: Endpoint,
    route: Route,
    size: FftSize,
    bus: Arc<Bus>,
) -> Result<CaptureResult> {
    let (tx, rx) = queue::queue(route, bus.lost.clone());
    let loopback = endpoint.backend.is_loopback();
    let run = |rate: u32, check: &mut dyn FnMut() -> Result<bool>| {
        consume(&bus, rx, route, size, rate, loopback, check)
    };
    #[cfg(all(windows, target_arch = "x86_64"))]
    if endpoint.backend == super::Backend::Asio {
        return super::asio::stream(&endpoint, tx, run);
    }
    system_input(endpoint, tx, run)
}

fn system_input<T>(
    endpoint: Endpoint,
    tx: queue::Writer,
    run: impl FnOnce(u32, &mut dyn FnMut() -> Result<bool>) -> Result<T>,
) -> Result<T> {
    use super::{check_shape, device_error};
    let route = tx.route;
    let (device, config) = endpoint.system_device()?;
    let channels = usize::from(config.channels());
    check_shape(config.sample_rate(), channels)?;
    route.validate(channels)?;
    let status = Arc::new(AtomicUsize::new(0));
    let events = status.clone();
    let error = move |e: cpal::Error| {
        let flag = match e.kind() {
            cpal::ErrorKind::Xrun => 1,
            cpal::ErrorKind::RealtimeDenied => 0,
            _ => 2,
        };
        events.fetch_or(flag, Ordering::Release);
    };
    macro_rules! make_stream {
        ($sample:ty) => {
            device.build_input_stream(
                config.clone().into(),
                input::<$sample>(tx, channels),
                error,
                None,
            )
        };
    }
    let stream = match config.sample_format() {
        SampleFormat::F32 => make_stream!(f32),
        SampleFormat::F64 => make_stream!(f64),
        SampleFormat::I16 => make_stream!(i16),
        SampleFormat::I24 => make_stream!(cpal::I24),
        SampleFormat::I32 => make_stream!(i32),
        SampleFormat::I8 => make_stream!(i8),
        SampleFormat::I64 => make_stream!(i64),
        SampleFormat::U8 => make_stream!(u8),
        SampleFormat::U16 => make_stream!(u16),
        SampleFormat::U32 => make_stream!(u32),
        SampleFormat::U64 => make_stream!(u64),
        other => return Err(Error::Device(format!("unsupported input format {other}"))),
    }
    .map_err(device_error)?;
    stream.play().map_err(device_error)?;
    let result = run(
        config.sample_rate(),
        &mut || match status.swap(0, Ordering::AcqRel) {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Device(
                "stream interrupted or device disconnected".into(),
            )),
        },
    );
    drop(stream);
    result
}

fn input<T: SizedSample>(
    mut writer: queue::Writer,
    channels: usize,
) -> impl FnMut(&[T], &cpal::InputCallbackInfo) + Send
where
    f32: FromSample<T>,
{
    move |data, _| writer.interleaved(data, channels)
}

fn consume(
    bus: &Bus,
    mut rx: Consumer<Packet>,
    route: Route,
    size: FftSize,
    rate: u32,
    loopback: bool,
    check: &mut dyn FnMut() -> Result<bool>,
) -> Result<CaptureResult> {
    let format = route.format(rate)?;
    let mut rolling = Rolling::new(format, size)?;
    let mut next = 0;
    let mut interruptions = 0;
    let mut last_input = Instant::now();
    let mut published = last_input;
    let mut warning = None;
    let mut invalidate = false;
    let mut dirty = false;
    loop {
        // Keep exactly the queued tail at the stop boundary. Waiting for
        // an empty queue could starve shutdown on a busy driver.
        let stopping = bus.stop.load(Ordering::Acquire);
        match check() {
            Ok(true) => {
                // Driver events have no sample position. Discard pending data
                // and begin a new history at a known post-event boundary.
                invalidate = true;
                for _ in 0..rx.slots() {
                    let _ = rx.pop();
                }
            }
            Ok(false) => {}
            Err(e) => {
                warning = Some(e.to_string());
                break;
            }
        }
        let queued = rx.slots();
        if queued == 0 {
            if stopping {
                break;
            }
            if last_input.elapsed() >= Duration::from_secs(3) {
                if !loopback {
                    warning = Some("no audio frames for 3 seconds".into());
                    break;
                }
                // WASAPI loopback may legitimately stop submitting buffers.
                invalidate = rolling.count > 0;
            }
            thread::sleep(Duration::from_millis(3));
            continue;
        }
        if loopback && last_input.elapsed() > Duration::from_millis(500) && rolling.count > 0 {
            invalidate = true;
        }
        last_input = Instant::now();
        for _ in 0..queued {
            let Ok(mut packet) = rx.pop() else {
                break;
            };
            if invalidate || next != packet.start {
                interruptions += 1;
                rolling = Rolling::new(format, size)?;
                invalidate = false;
            }
            next = packet.start.wrapping_add(packet.frames_mut().len());
            rolling.push(packet.frames_mut())?;
            dirty = true;
        }
        if stopping {
            break;
        }
        if dirty && published.elapsed() >= Duration::from_millis(40) {
            let snapshot = Arc::new(rolling.snapshot(
                route,
                bus.lost.load(Ordering::Relaxed),
                interruptions,
            )?);
            if let Ok(mut slot) = bus.latest.lock() {
                *slot = Some(snapshot);
            }
            published = Instant::now();
            dirty = false;
        }
    }
    if rolling.count == 0 {
        return Err(warning.map_or(Error::Cancelled, Error::Device));
    }
    Ok(CaptureResult {
        clip: rolling.freeze()?,
        route,
        lost_frames: bus.lost.load(Ordering::Relaxed),
        interruptions,
        warning,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_keeps_the_last_accepted_partial_packet() {
        let bus = Bus::default();
        let route = Route::first(2).unwrap();
        let (mut writer, rx) = queue::queue(route, bus.lost.clone());
        writer.write(523, |i| [i as f32, 0.125]);
        bus.stop.store(true, Ordering::Release);
        let result = consume(
            &bus,
            rx,
            route,
            FftSize::default(),
            48000,
            false,
            &mut || Ok(false),
        )
        .unwrap();
        assert_eq!(result.clip.frames().len(), 523);
        assert_eq!(result.clip.frames()[522], [522., 0.125]);
    }

    #[test]
    fn queue_overflow_never_splices_discontinuous_audio() {
        let bus = Bus::default();
        let route = Route::first(2).unwrap();
        let (mut writer, rx) = queue::queue(route, bus.lost.clone());
        writer.write(queue::CAPACITY * queue::PACKET + 93, |_| [0.5; 2]);
        let mut polls = 0;
        let take = consume(
            &bus,
            rx,
            route,
            FftSize::default(),
            48000,
            false,
            &mut || {
                polls += 1;
                if polls == 2 {
                    writer.write(128, |_| [-0.5; 2]);
                    bus.stop.store(true, Ordering::Release);
                }
                Ok(false)
            },
        )
        .unwrap();
        assert_eq!(take.interruptions, 1);
        assert_eq!(take.lost_frames, 93);
        assert_eq!(take.clip.frames(), &[[-0.5; 2]; 128]);
    }

    #[test]
    fn driver_reset_invalidates_pending_data_and_disconnect_preserves_the_tail() {
        let bus = Bus::default();
        let route = Route::first(1).unwrap();
        let (mut writer, rx) = queue::queue(route, bus.lost.clone());
        let mut polls = 0;
        let take = consume(
            &bus,
            rx,
            route,
            FftSize::default(),
            44100,
            false,
            &mut || {
                polls += 1;
                match polls {
                    1 => {
                        writer.write(301, |_| [0.1; 2]);
                        Ok(false)
                    }
                    2 => {
                        writer.write(511, |_| [0.5; 2]);
                        Ok(true)
                    }
                    3 => {
                        writer.write(203, |_| [0.7; 2]);
                        Ok(false)
                    }
                    _ => Err(Error::Device("disconnected".into())),
                }
            },
        )
        .unwrap();
        assert_eq!(take.interruptions, 1);
        assert_eq!(take.clip.frames(), &[[0.7; 2]; 203]);
        assert!(take.warning.unwrap().contains("disconnected"));
    }
}
