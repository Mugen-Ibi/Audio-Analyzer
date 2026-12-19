//! Optional, explicit audition of a clip. Never feed a live input back to
//! speakers. Resampling and gain affect the monitor only, not measurements.

use std::{
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use super::{check_shape, device_error};
use crate::{Clip, Error, Frame, Result};
use cpal::{
    FromSample, SampleFormat, SizedSample,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};

#[derive(Default)]
struct Transport {
    position: AtomicUsize,
    repeat: AtomicBool,
    gain: AtomicU32,
    stop: AtomicBool,
    ended: AtomicBool,
    error: AtomicBool,
    callbacks: AtomicUsize,
    // One-based to distinguish a seek to frame zero from no pending seek.
    seek: AtomicUsize,
}

/// The monitor has a fixed range. Starting or seeking is explicit and never
/// modifies the clip. Call finish after is_finished to surface driver errors.
pub struct Audition {
    range: Range<usize>,
    transport: Arc<Transport>,
    handle: Option<JoinHandle<Result<()>>>,
}

impl Audition {
    pub fn start(
        clip: Clip,
        range: Range<usize>,
        start: usize,
        repeat: bool,
        gain: f32,
    ) -> Result<Self> {
        clip.region(range.clone())?;
        if !range.contains(&start) || !(0.0..=1.0).contains(&gain) {
            return Err(Error::Range);
        }
        let transport = Arc::new(Transport {
            position: AtomicUsize::new(start),
            repeat: AtomicBool::new(repeat),
            gain: AtomicU32::new(gain.to_bits()),
            ..Default::default()
        });
        let state = transport.clone();
        let active = range.clone();
        let handle = thread::Builder::new()
            .name("sonde-output".into())
            .spawn(move || monitor(clip, range, start, state))?;
        Ok(Self {
            range: active,
            transport,
            handle: Some(handle),
        })
    }

    pub fn position(&self) -> usize {
        self.transport
            .seek
            .load(Ordering::Acquire)
            .checked_sub(1)
            .unwrap_or_else(|| self.transport.position.load(Ordering::Acquire))
    }
    pub fn ready(&self) -> bool {
        self.transport.callbacks.load(Ordering::Acquire) > 0
    }

    /// Seek inside the current range without reopening the device. The most
    /// recent request takes effect at the next hardware buffer boundary.
    pub fn seek(&self, frame: usize) -> Result<()> {
        if !self.range.contains(&frame) || self.transport.ended.load(Ordering::Acquire) {
            return Err(Error::Range);
        }
        self.transport.seek.store(frame + 1, Ordering::Release);
        Ok(())
    }

    pub fn set_gain(&self, gain: f32) {
        if (0.0..=1.0).contains(&gain) {
            self.transport.gain.store(gain.to_bits(), Ordering::Relaxed);
        }
    }
    pub fn set_repeat(&self, repeat: bool) {
        self.transport.repeat.store(repeat, Ordering::Release);
    }
    pub fn stop(&self) {
        self.transport.stop.store(true, Ordering::Release);
    }
    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn finish(mut self) -> Result<()> {
        self.stop();
        self.handle
            .take()
            .expect("single owner")
            .join()
            .map_err(|_| Error::Device("output worker stopped unexpectedly".into()))?
    }
}

impl Drop for Audition {
    fn drop(&mut self) {
        self.stop();
    }
}

fn monitor(clip: Clip, range: Range<usize>, start: usize, state: Arc<Transport>) -> Result<()> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| Error::Device("no default output".into()))?;
    let config = device.default_output_config().map_err(device_error)?;
    let channels = usize::from(config.channels());
    check_shape(config.sample_rate(), channels)?;
    let player = Player::new(clip, range, start, config.sample_rate(), state.clone());
    if state.stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let events = state.clone();
    let error = move |e: cpal::Error| {
        if !matches!(e.kind(), cpal::ErrorKind::RealtimeDenied) {
            events.error.store(true, Ordering::Release);
        }
    };
    macro_rules! open {
        ($sample:ty) => {
            device.build_output_stream(
                config.clone().into(),
                callback::<$sample>(player, channels),
                error,
                None,
            )
        };
    }
    let stream = match config.sample_format() {
        SampleFormat::F32 => open!(f32),
        SampleFormat::F64 => open!(f64),
        SampleFormat::I16 => open!(i16),
        SampleFormat::I24 => open!(cpal::I24),
        SampleFormat::I32 => open!(i32),
        SampleFormat::U16 => open!(u16),
        SampleFormat::U8 => open!(u8),
        other => {
            return Err(Error::Device(format!(
                "unsupported output sample format {other}"
            )));
        }
    }
    .map_err(device_error)?;
    stream.play().map_err(device_error)?;
    // Position can be constant for a loop whose period divides a buffer.
    // Detect a dead stream using a monotonically wrapping callback counter.
    let mut last = 0;
    let mut updated = Instant::now();
    while !state.stop.load(Ordering::Acquire) {
        if state.error.load(Ordering::Acquire) {
            return Err(Error::Device("output interrupted".into()));
        }
        if state.ended.load(Ordering::Acquire) {
            // Let the final output buffers drain, without leaving a silent
            // stream running for the remainder of the application lifetime.
            thread::sleep(Duration::from_millis(80));
            break;
        }
        let now = state.callbacks.load(Ordering::Acquire);
        if now != last {
            last = now;
            updated = Instant::now();
        }
        if updated.elapsed() > Duration::from_secs(3) {
            return Err(Error::Device("output stopped responding".into()));
        }
        thread::sleep(Duration::from_millis(5));
    }
    drop(stream);
    Ok(())
}

fn callback<S: SizedSample + FromSample<f32>>(
    mut player: Player,
    channels: usize,
) -> impl FnMut(&mut [S], &cpal::OutputCallbackInfo) + Send {
    move |data, _| player.render(data, channels)
}

const TAPS: usize = 64;
const PHASES: usize = 1024;

struct Player {
    clip: Clip,
    range: Range<usize>,
    state: Arc<Transport>,
    at: f64,
    step: f64,
    fade_start: f64,
    fade_length: f64,
    filter: Vec<f32>,
    gain: f32,
}

impl Player {
    fn new(
        clip: Clip,
        range: Range<usize>,
        start: usize,
        rate: u32,
        state: Arc<Transport>,
    ) -> Self {
        let input = f64::from(clip.format().rate());
        let step = input / f64::from(rate);
        let filter = if step == 1. {
            Vec::new()
        } else {
            sinc_table(step)
        };
        let gain = f32::from_bits(state.gain.load(Ordering::Relaxed));
        Self {
            clip,
            range,
            state,
            step,
            at: start as f64,
            fade_start: start as f64,
            fade_length: input * 0.004,
            filter,
            gain,
        }
    }

    fn render<S: SizedSample + FromSample<f32>>(&mut self, data: &mut [S], channels: usize) {
        let pending = self.state.seek.swap(0, Ordering::AcqRel);
        if let Some(frame) = pending.checked_sub(1).filter(|f| self.range.contains(f)) {
            self.at = frame as f64;
            self.fade_start = self.at;
        }
        let silent = self.state.stop.load(Ordering::Acquire);
        let mut dest = data.chunks_exact_mut(channels);
        for frame in dest.by_ref() {
            let [l, r] = if silent { [0.; 2] } else { self.next() };
            if channels == 1 {
                frame[0] = S::from_sample((l + r) * 0.5);
            } else {
                frame[0] = S::from_sample(l);
                frame[1] = S::from_sample(r);
                frame[2..].fill(S::EQUILIBRIUM);
            }
        }
        dest.into_remainder().fill(S::EQUILIBRIUM);
        self.state
            .position
            .store((self.at as usize).min(self.range.end), Ordering::Release);
        self.state.callbacks.fetch_add(1, Ordering::Release);
    }

    fn next(&mut self) -> Frame {
        let end = self.range.end as f64;
        if self.at >= end {
            if self.state.repeat.load(Ordering::Relaxed) {
                self.at = self.range.start as f64 + (self.at - end) % self.range.len() as f64;
                self.fade_start = self.range.start as f64;
            } else {
                self.state.ended.store(true, Ordering::Release);
                return [0.; 2];
            }
        }
        let i = self.at as usize;
        let sample = if self.filter.is_empty() {
            self.clip.frames()[i]
        } else {
            let length = self.filter.len() / PHASES;
            let phase = (self.at.fract() * PHASES as f64) as usize;
            let taps = &self.filter[phase * length..(phase + 1) * length];
            let mut sum = [0.; 2];
            for (j, &weight) in taps.iter().enumerate() {
                let index = (i + j + 1).wrapping_sub(length / 2);
                if self.range.contains(&index) {
                    let frame = self.clip.frames()[index];
                    sum[0] += weight * frame[0];
                    sum[1] += weight * frame[1];
                }
            }
            sum
        };
        let fade = ((self.at - self.fade_start).min(end - self.at) / self.fade_length).clamp(0., 1.)
            as f32;
        let target = f32::from_bits(self.state.gain.load(Ordering::Relaxed));
        self.gain += (target - self.gain) * 0.01;
        self.at += self.step;
        sample.map(|s| (s * self.gain * fade).clamp(-1., 1.))
    }
}

/// Phase table for a Hann-windowed band-limited interpolator. Cut off below
/// the lower of the two Nyquist frequencies when rates differ.
fn sinc_table(step: f64) -> Vec<f32> {
    use std::f64::consts::PI;
    let cutoff = 0.95 / step.max(1.);
    // At very different rates the transition band gets narrower in source
    // samples. Increase support in proportion to the decimation ratio.
    let length = TAPS * ((step * 0.5).ceil() as usize).max(1);
    let mut weights = vec![0.; PHASES * length];
    for (i, taps) in weights.chunks_exact_mut(length).enumerate() {
        let mut total = 0.;
        let half = length as f64 * 0.5;
        for (j, v) in taps.iter_mut().enumerate() {
            let t = (j + 1) as f64 - half - i as f64 / PHASES as f64;
            let sinc = if t == 0. {
                cutoff
            } else {
                (cutoff * PI * t).sin() / (PI * t)
            };
            let weight = sinc * (0.5 + 0.5 * (PI * t / half).cos());
            total += weight;
            *v = weight as f32;
        }
        for v in taps {
            *v /= total as f32;
        }
    }
    weights
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Format;

    fn player(rate: u32, output: u32, frames: Vec<Frame>, range: Range<usize>) -> Player {
        let clip = Clip::new(Format::new(rate, true).unwrap(), frames).unwrap();
        let state = Arc::new(Transport::default());
        state.gain.store(1.0f32.to_bits(), Ordering::Relaxed);
        Player::new(clip, range.clone(), range.start, output, state)
    }

    #[test]
    fn resampling_rejects_aliases_at_normal_and_large_rate_changes() {
        for (source, output) in [(96000, 48000), (192000, 44100), (384000, 8000)] {
            let n = source as usize / 10;
            let data = (0..n)
                .map(|i| {
                    let phase = std::f64::consts::TAU * i as f64 / f64::from(source);
                    [
                        0.5 * (1000. * phase).sin() as f32,
                        0.5 * (0.75 * f64::from(output) * phase).sin() as f32,
                    ]
                })
                .collect();
            let mut p = player(source, output, data, 0..n);
            let mut result = vec![0f32; output as usize / 10 * 2];
            p.render(&mut result, 2);
            let mut sums = [0f64; 2];
            let stereo = result.as_chunks::<2>().0;
            let middle = &stereo[stereo.len() / 4..3 * stereo.len() / 4];
            for f in middle {
                for ch in 0..2 {
                    sums[ch] += f64::from(f[ch]).powi(2);
                }
            }
            let rms = sums.map(|v| (v / middle.len() as f64).sqrt());
            assert!(
                (rms[0] - 0.5 / std::f64::consts::SQRT_2).abs() < 0.0015,
                "{source}: {rms:?}"
            );
            assert!(rms[1] < 0.0003, "{source}: {rms:?}");
        }
    }

    #[test]
    fn looping_a_buffer_aligned_region_still_advances_the_watchdog() {
        let mut p = player(48000, 48000, vec![[0.4, -0.4]; 2048], 128..1152);
        p.state.repeat.store(true, Ordering::Release);
        for i in 1..=20 {
            let mut out = [0f32; 2048];
            p.render(&mut out, 2);
            assert_eq!(p.state.position.load(Ordering::Acquire), 1152);
            assert_eq!(p.state.callbacks.load(Ordering::Acquire), i);
            assert!(!p.state.ended.load(Ordering::Acquire));
            assert_eq!(&out[0..2], &[0., 0.]);
            assert_eq!(&out[1000..1002], &[0.4, -0.4]);
        }
        p.state.repeat.store(false, Ordering::Release);
        let mut out = [1f32; 16];
        p.render(&mut out, 2);
        assert_eq!(out, [0.; 16]);
        assert!(p.state.ended.load(Ordering::Acquire));
    }

    #[test]
    fn seeks_mute_and_multichannel_output_stay_inside_the_selection() {
        let mut data = vec![[1., -1.]; 3000];
        data[300..1800].fill([0.; 2]);
        let mut p = player(44100, 48000, data, 300..1800);
        let mut out = [1f32; 16000];
        p.render(&mut out, 6);
        assert!(out.iter().all(|&x| x == 0.));

        let mut p = player(48000, 48000, vec![[0.8, 0.2]; 3000], 0..3000);
        p.state.seek.store(401, Ordering::Release);
        let mut frames = [1f32; 4096];
        p.render(&mut frames, 4);
        assert_eq!(p.state.position.load(Ordering::Acquire), 1424);
        assert_eq!(frames[0], 0.);
        assert_eq!(&frames[1024..1028], &[0.8, 0.2, 0., 0.]);
        let mut mono = [1f32; 256];
        p.render(&mut mono, 1);
        assert!(mono.iter().all(|&x| (x - 0.5).abs() < 1e-6));
        p.state.stop.store(true, Ordering::Release);
        let mut quiet = [0u16; 512];
        p.render(&mut quiet, 2);
        assert!(quiet.iter().all(|&x| x == 32768));
    }

    #[test]
    fn monitor_limits_overs_and_fades_extreme_short_clips() {
        let mut p = player(44100, 44100, vec![[4., -12.]; 1024], 0..1024);
        let mut integer = [0i16; 2050];
        p.render(&mut integer, 2);
        assert_eq!(integer[0], 0);
        assert_eq!(integer[1024], i16::MAX);
        assert_eq!(integer[1025], i16::MIN);
        assert_eq!(&integer[2048..], &[0, 0]);
        let mut p = player(384000, 8000, vec![[1.; 2]; 1], 0..1);
        p.state.repeat.store(true, Ordering::Release);
        let mut out = [1f32; 16];
        p.render(&mut out, 2);
        assert!(out.iter().all(|x| x.is_finite() && x.abs() <= 1.));
    }
}

#[cfg(test)]
#[test]
fn resampled_output_callback_performs_no_allocations() {
    let clip = Clip::new(
        crate::Format::new(48000, true).unwrap(),
        vec![[0.1, -0.4]; 4800],
    )
    .unwrap();
    let state = Arc::new(Transport::default());
    state.repeat.store(true, Ordering::Release);
    state.gain.store(1f32.to_bits(), Ordering::Release);
    let mut player = Player::new(clip, 0..4800, 0, 44100, state);
    let mut out = [0f32; 2048];
    let counts = allocation_counter::measure(|| {
        for _ in 0..20 {
            player.render(std::hint::black_box(&mut out), 2);
        }
    });
    assert_eq!(counts.count_total, 0);
    assert!(out.iter().any(|s| s.abs() > 0.05));
}
