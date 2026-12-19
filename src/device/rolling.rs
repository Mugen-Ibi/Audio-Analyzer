//! Streaming analysis. Only the device worker touches this state. The GUI can
//! miss any number of snapshots: each contains a complete recent history.

use crate::{
    Clip, Format, Frame, Result, Route,
    analysis::{
        Alignment, BANDS, Column, Envelope, FftSize, HistoryPoint, LogScale, Meter, Reading,
        Spectrogram, Transform, estimate,
    },
    signal::sanitize,
};
use std::{collections::VecDeque, time::Instant};

pub const MEMORY_SECONDS: usize = 30;

#[derive(Debug)]
pub struct Live {
    pub updated: Instant,
    pub reading: Reading,
    pub scope: Vec<Frame>,
    pub waveform: Vec<Envelope>,
    pub route: Route,
    pub lost_frames: usize,
    pub interruptions: usize,
    pub repaired: usize,
}

pub(super) struct Rolling {
    pub format: Format,
    pub count: usize,
    pub repaired: usize,
    recent: VecDeque<Frame>,
    capacity: usize,
    window: Vec<Frame>,
    filled: usize,
    transform: Transform,
    scale: LogScale,
    meter: Meter,
    partial: Vec<Frame>,
    history: VecDeque<HistoryPoint>,
    waveform: VecDeque<Envelope>,
    map: VecDeque<Column>,
    map_steps: usize,
    decay: f64,
    last_alignment: usize,
    alignment: Option<Alignment>,
}

impl Rolling {
    pub fn new(format: Format, size: FftSize) -> Result<Self> {
        let n = size.get();
        let rate = format.rate() as usize;
        let capacity = rate * MEMORY_SECONDS;
        let seconds = format.seconds(n / 2);
        Ok(Self {
            format,
            capacity,
            count: 0,
            repaired: 0,
            recent: VecDeque::with_capacity(capacity),
            window: vec![[0.; 2]; n],
            filled: 0,
            transform: Transform::new(format, size, n),
            scale: LogScale::new(format, size),
            meter: Meter::new(format, 0, true)?,
            partial: Vec::with_capacity((rate + 5) / 10),
            history: VecDeque::new(),
            waveform: VecDeque::new(),
            map: VecDeque::new(),
            // Group adjacent windows for a maximum of 40 columns per second.
            map_steps: rate.div_ceil(40 * (n / 2)).max(1),
            decay: (-seconds / 0.7).exp().max(0.8),
            last_alignment: 0,
            alignment: None,
        })
    }

    pub fn push(&mut self, frames: &mut [Frame]) -> Result<()> {
        let rate = self.format.rate() as usize;
        let tick = (rate + 5) / 10;
        let remove = (self.recent.len() + frames.len()).saturating_sub(self.capacity);
        self.recent.drain(..remove);
        self.recent.extend(frames.iter().copied());
        // Keep the raw ring untouched for the final repaired-sample count.
        self.repaired += sanitize(self.format, frames);
        let n = self.window.len();
        let hop = n / 2;
        let mut input = &frames[..];
        while !input.is_empty() {
            let take = input
                .len()
                .min(n - self.filled)
                .min(tick - self.partial.len());
            let (chunk, remaining) = input.split_at(take);
            input = remaining;
            self.window[self.filled..self.filled + take].copy_from_slice(chunk);
            self.filled += take;
            self.partial.extend_from_slice(chunk);
            self.count += take;
            if self.partial.len() == tick {
                let point = self.meter.live_block(&self.partial)?;
                bounded_push(&mut self.history, point, MEMORY_SECONDS * 10);
                for part in self.partial.chunks(tick.div_ceil(5)) {
                    bounded_push(
                        &mut self.waveform,
                        Envelope::measure(part),
                        MEMORY_SECONDS * 50,
                    );
                }
                self.partial.clear();
            }
            if self.filled == n {
                self.transform.push(&self.window, self.decay);
                if ((self.count - n) / hop).is_multiple_of(self.map_steps) {
                    let max = self.capacity.div_ceil(hop * self.map_steps);
                    bounded_push(&mut self.map, [0; BANDS], max);
                }
                self.scale.project(
                    &self.transform.latest,
                    self.map.back_mut().expect("first window creates a column"),
                );
                self.window.copy_within(hop.., 0);
                self.filled = hop;
            }
        }
        Ok(())
    }

    fn tail(&self, length: usize) -> Vec<Frame> {
        let start = self.recent.len().saturating_sub(length);
        let mut tail: Vec<_> = self.recent.range(start..).copied().collect();
        sanitize(self.format, &mut tail);
        tail
    }

    pub fn snapshot(
        &mut self,
        route: Route,
        lost_frames: usize,
        interruptions: usize,
    ) -> Result<Live> {
        let rate = self.format.rate() as usize;
        if self.format.stereo() && self.count - self.last_alignment >= rate {
            let tail = self.tail(65536);
            self.alignment = estimate(self.format, &tail, self.count - tail.len());
            self.last_alignment = self.count;
        }
        let spectrum = self.transform.snapshot();
        Ok(Live {
            reading: Reading {
                region: self.count - self.recent.len()..self.count,
                levels: self.meter.snapshot(false)?,
                peaks: spectrum.peaks(8),
                spectrum,
                history: self.history.iter().copied().collect(),
                map: Spectrogram {
                    columns: self.map.iter().copied().collect(),
                    margin: 0.,
                },
                findings: Vec::new(),
                alignment: self.alignment,
            },
            scope: self.tail(rate / 10),
            waveform: self.waveform.iter().copied().collect(),
            route,
            lost_frames,
            interruptions,
            repaired: self.repaired,
            updated: Instant::now(),
        })
    }

    pub fn freeze(self) -> Result<Clip> {
        Clip::new(self.format, self.recent.into())
    }
}

fn bounded_push<T>(queue: &mut VecDeque<T>, item: T, max: usize) {
    if queue.len() == max {
        queue.pop_front();
    }
    queue.push_back(item);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::FftSize;

    #[test]
    fn rolling_history_is_contiguous_bounded_and_freezes_in_order() {
        let f = Format::new(8000, true).unwrap();
        let mut stream = Rolling::new(f, FftSize::new(2048).unwrap()).unwrap();
        let n = 8000 * (MEMORY_SECONDS + 1);
        let mut data: Vec<_> = (0..n).map(|i| [i as f32 / n as f32, -0.25]).collect();
        data[n - 1][1] = f32::NAN;
        for chunk in data.chunks_mut(127) {
            stream.push(chunk).unwrap();
        }
        let snapshot = stream.snapshot(Route::first(2).unwrap(), 0, 0).unwrap();
        assert_eq!(snapshot.reading.region, 8000..n);
        assert_eq!(snapshot.reading.history.len(), 10 * MEMORY_SECONDS);
        assert_eq!(snapshot.waveform.len(), 50 * MEMORY_SECONDS);
        assert!(snapshot.scope.iter().flatten().all(|s| s.is_finite()));
        assert_eq!(snapshot.repaired, 1);
        let clip = stream.freeze().unwrap();
        assert_eq!(clip.repaired(), 1);
        assert_eq!(clip.frames(), &data[8000..]);
    }
}

/// Synthetic endurance harness. It runs faster than wall time, with no
/// microphone or playback devices. Durations are deliberately opt-in.
#[cfg(test)]
#[test]
#[ignore = "cargo test --release --lib synthetic_stream -- --ignored --nocapture"]
fn synthetic_stream() {
    use std::time::Duration;
    const BLOCK: usize = 256;
    let requested = std::env::var("SONDE_STRESS_SECONDS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(120)
        .clamp(31, 7200);
    for (rate, n, seconds) in [
        (44_100, 1024, 32),
        (96_000, 8192, requested),
        (384_000, 32768, 32),
    ] {
        let f = Format::new(rate as u32, true).unwrap();
        let mut stream = Rolling::new(f, FftSize::new(n).unwrap()).unwrap();
        let route = Route::first(2).unwrap();
        let start = Instant::now();
        let mut data = [[0.; 2]; BLOCK];
        let mut seed = 73u32;
        let mut frames = 0;
        let mut max_update = Duration::ZERO;
        let mut last = None;
        let mut slow = 0;
        for tick in 0..25 * seconds {
            let at = Instant::now();
            let boundary = (tick + 1) * rate / 25;
            while frames < boundary {
                let chunk = &mut data[..BLOCK.min(boundary - frames)];
                for frame in &mut *chunk {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let x = seed as i32 as f32 * 2f32.powi(-33);
                    *frame = [x, x * 0.5];
                }
                frames += chunk.len();
                stream.push(chunk).unwrap();
            }
            let live = stream.snapshot(route, 0, 0).unwrap();
            assert_eq!(live.reading.region.end, frames);
            assert_eq!(live.reading.region.len(), frames.min(MEMORY_SECONDS * rate));
            assert!(live.reading.map.columns.len() <= 40 * MEMORY_SECONDS);
            assert!(live.reading.history.len() <= 10 * MEMORY_SECONDS);
            assert!(live.waveform.len() <= 50 * MEMORY_SECONDS);
            assert_eq!(live.repaired, 0);
            assert_eq!(live.lost_frames, 0);
            last = Some(live);
            let elapsed = at.elapsed();
            max_update = max_update.max(elapsed);
            slow += usize::from(elapsed > Duration::from_millis(40));
        }
        let elapsed = start.elapsed().as_secs_f64();
        let live = last.unwrap();
        assert_eq!(live.reading.alignment.unwrap().lag_frames, 0);
        assert!((live.reading.spectrum.bins[70].transfer.unwrap().gain_db + 6.0206).abs() < 0.001);
        assert!(live.reading.levels.integrated_lufs.unwrap().is_finite());
        assert_eq!(
            stream.freeze().unwrap().frames().len(),
            rate * MEMORY_SECONDS
        );
        eprintln!(
            "{rate} Hz, FFT {n}, {frames} frames / {seconds} s, {} updates in {elapsed:.3} s ({:.1}x real time), max {max_update:?}, {slow} over 40 ms",
            25 * seconds,
            seconds as f64 / elapsed
        );
    }
}
