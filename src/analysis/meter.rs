use ebur128::{EbuR128, Mode};
use serde::Serialize;

use crate::{Format, Frame, Result};

use super::spectrum::power_db;

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Channel {
    pub peak_dbfs: f32,
    pub peak_frame: usize,
    pub rms_dbfs: f32,
    pub true_peak_dbtp: f32,
    pub dc: f32,
    pub full_scale_samples: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Levels {
    pub channels: Vec<Channel>,
    pub integrated_lufs: Option<f32>,
    pub momentary_lufs: Option<f32>,
    pub short_term_lufs: Option<f32>,
    pub range_lu: Option<f32>,
    pub correlation: Option<f32>,
    /// Power of (L+R)/2 relative to the mean channel power, in dB.
    pub mono_change_db: Option<f32>,
}

impl Levels {
    pub fn peak(&self) -> &Channel {
        self.channels
            .iter()
            .max_by(|a, b| a.peak_dbfs.total_cmp(&b.peak_dbfs))
            .expect("one or two channels")
    }

    pub fn true_peak(&self) -> f32 {
        self.channels
            .iter()
            .map(|v| v.true_peak_dbtp)
            .fold(-160., f32::max)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    FullScale,
    Cancellation,
    Quiet,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Finding {
    pub kind: Kind,
    pub start: usize,
    pub end: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct HistoryPoint {
    pub end: usize,
    pub momentary: Option<f32>,
    pub short: Option<f32>,
    pub correlation: Option<f32>,
    pub peak: f32,
}

#[derive(Default, Clone, Copy)]
struct Accumulator {
    squares: [f64; 2],
    sum: [f64; 2],
    product: f64,
    peak: Frame,
    peak_frame: [usize; 2],
    overs: [usize; 2],
    count: usize,
}

impl Accumulator {
    fn push(&mut self, frame: Frame, at: usize) {
        for (ch, x) in frame.into_iter().enumerate() {
            self.squares[ch] += f64::from(x).powi(2);
            self.sum[ch] += f64::from(x);
            if x.abs() > self.peak[ch] {
                self.peak[ch] = x.abs();
                self.peak_frame[ch] = at;
            }
            self.overs[ch] += usize::from(x.abs() >= 1.);
        }
        self.product += f64::from(frame[0]) * f64::from(frame[1]);
        self.count += 1;
    }

    fn correlation(&self) -> Option<f32> {
        let norm = (self.squares[0] * self.squares[1]).sqrt();
        (norm > 1e-14 * self.count as f64).then(|| (self.product / norm).clamp(-1., 1.) as f32)
    }

    fn mono_change(&self) -> Option<f32> {
        let total = self.squares[0] + self.squares[1];
        (total > 1e-14 * self.count as f64).then(|| power_db(0.5 + self.product / total))
    }
}

/// Uncentered normalized cross-product for a short stereo scope window.
/// Pass actual stereo data. Silence or a missing side gives no correlation.
pub fn stereo_correlation(frames: &[Frame]) -> Option<f32> {
    let mut stats = Accumulator::default();
    for (i, &pair) in frames.iter().enumerate() {
        stats.push(pair, i);
    }
    stats.correlation()
}

pub(crate) struct Meter {
    format: Format,
    ebu: EbuR128,
    stats: Accumulator,
    mono: Vec<f32>,
    offset: usize,
}

fn finite(x: f64) -> Option<f32> {
    x.is_finite().then_some(x as f32)
}

pub(crate) fn amplitude_db(x: f32) -> f32 {
    power_db(f64::from(x).powi(2))
}

impl Meter {
    pub(crate) fn new(format: Format, offset: usize, live: bool) -> Result<Self> {
        let mut mode = Mode::I | Mode::LRA | Mode::TRUE_PEAK;
        // Bounded history in an open-ended session. Offline reports use exact
        // gating blocks; live values use the crate's fixed 0.1 LU histogram.
        if live {
            mode |= Mode::HISTOGRAM;
        }
        let ebu = EbuR128::new(format.channels() as u32, format.rate(), mode)?;
        Ok(Self {
            format,
            ebu,
            offset,
            stats: Accumulator {
                peak_frame: [offset; 2],
                ..Default::default()
            },
            mono: Vec::with_capacity(if format.stereo() {
                0
            } else {
                format.rate() as usize / 10 + 1
            }),
        })
    }

    fn feed(&mut self, frames: &[Frame]) -> Result<()> {
        if self.format.stereo() {
            self.ebu.add_frames_f32(frames.as_flattened())?;
        } else {
            self.mono.clear();
            self.mono.extend(frames.iter().map(|s| s[0]));
            self.ebu.add_frames_f32(&self.mono)?;
        }
        Ok(())
    }

    fn momentary(&self) -> Result<Option<f32>> {
        if self.stats.count < ((self.format.rate() as usize + 5) / 10) * 4 {
            return Ok(None);
        }
        Ok(finite(self.ebu.loudness_momentary()?))
    }

    fn short(&self) -> Result<Option<f32>> {
        if self.stats.count < ((self.format.rate() as usize + 5) / 10) * 30 {
            return Ok(None);
        }
        Ok(finite(self.ebu.loudness_shortterm()?))
    }

    /// Add at most 100 ms at a time. Clip time is always an absolute frame
    /// offset, including when the user is measuring a subrange.
    fn block(
        &mut self,
        frames: &[Frame],
        mut events: Option<&mut Detector>,
    ) -> Result<HistoryPoint> {
        self.feed(frames)?;
        let start = self.offset + self.stats.count;
        let mut block = Accumulator::default();
        for (i, &f) in frames.iter().enumerate() {
            let at = start + i;
            self.stats.push(f, at);
            block.push(f, at);
            if let Some(d) = events.as_mut()
                && f[0].abs().max(f[1].abs()) >= 1.
            {
                d.over(at);
            }
        }
        let correlation = if self.format.stereo() {
            block.correlation()
        } else {
            None
        };
        let peak = amplitude_db(block.peak[0].max(block.peak[1]));
        let end = start + frames.len();
        if let Some(d) = events {
            let cancellation = correlation.is_some_and(|r| r < -0.5)
                && block.mono_change().is_some_and(|db| db < -6.)
                && peak >= -60.;
            d.run(Kind::Cancellation, cancellation, start);
            d.run(Kind::Quiet, peak < -80., start);
        }
        Ok(HistoryPoint {
            end,
            momentary: self.momentary()?,
            short: self.short()?,
            correlation,
            peak,
        })
    }

    pub(crate) fn snapshot(&mut self, final_block: bool) -> Result<Levels> {
        let stats = &self.stats;
        let count = stats.count.max(1) as f64;
        let long = stats.count >= ((self.format.rate() as usize + 5) / 10) * 30;
        let integrated_lufs = finite(self.ebu.loudness_global()?);
        let range_lu = if long && integrated_lufs.is_some() {
            finite(self.ebu.loudness_range()?)
        } else {
            None
        };
        let momentary_lufs = self.momentary()?;
        let short_term_lufs = self.short()?;
        if final_block {
            // Flush the true-peak FIR after reading all duration-dependent
            // values. Padding must never enter the loudness or RMS results.
            self.ebu.add_frames_f32(&[0.; 64])?;
        }
        let mut channels = Vec::with_capacity(self.format.channels());
        for i in 0..self.format.channels() {
            channels.push(Channel {
                peak_dbfs: amplitude_db(stats.peak[i]),
                peak_frame: stats.peak_frame[i],
                rms_dbfs: power_db(stats.squares[i] / count),
                true_peak_dbtp: power_db(self.ebu.true_peak(i as u32)?.powi(2)),
                dc: (stats.sum[i] / count) as f32,
                full_scale_samples: stats.overs[i],
            });
        }
        Ok(Levels {
            channels,
            integrated_lufs,
            momentary_lufs,
            short_term_lufs,
            range_lu,
            correlation: if self.format.stereo() {
                stats.correlation()
            } else {
                None
            },
            mono_change_db: if self.format.stereo() {
                stats.mono_change()
            } else {
                None
            },
        })
    }

    #[cfg(feature = "devices")]
    pub(crate) fn live_block(&mut self, frames: &[Frame]) -> Result<HistoryPoint> {
        self.block(frames, None)
    }
}

struct Detector {
    rate: usize,
    events: Vec<Finding>,
    last_over: Option<usize>,
    quiet: Option<usize>,
    phase: Option<usize>,
}

impl Detector {
    fn over(&mut self, at: usize) {
        if let Some(last) = self.last_over {
            let item = &mut self.events[last];
            if at - item.end <= self.rate / 10 {
                item.end = at + 1;
                return;
            }
        }
        self.last_over = Some(self.events.len());
        self.events.push(Finding {
            kind: Kind::FullScale,
            start: at,
            end: at + 1,
        });
    }

    fn run(&mut self, kind: Kind, active: bool, start: usize) {
        let (run, min_ms) = match kind {
            Kind::Cancellation => (&mut self.phase, 200),
            Kind::Quiet => (&mut self.quiet, 300),
            Kind::FullScale => return,
        };
        if active {
            run.get_or_insert(start);
        } else if let Some(from) = run.take()
            && start - from >= (self.rate * min_ms).div_ceil(1000)
        {
            self.events.push(Finding {
                kind,
                start: from,
                end: start,
            });
        }
    }
}

pub(super) fn measure(
    format: Format,
    frames: &[Frame],
    offset: usize,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<(Levels, Vec<HistoryPoint>, Vec<Finding>)> {
    let rate = format.rate() as usize;
    let step = (rate + 5) / 10;
    let mut meter = Meter::new(format, offset, false)?;
    let mut detector = Detector {
        rate,
        events: Vec::new(),
        last_over: None,
        quiet: None,
        phase: None,
    };
    let mut history = Vec::with_capacity(frames.len().div_ceil(step));
    for (i, section) in frames.chunks(step).enumerate() {
        if !progress((i * step) as f32 / frames.len() as f32) {
            return Err(crate::Error::Cancelled);
        }
        history.push(meter.block(section, Some(&mut detector))?);
    }
    let end = offset + frames.len();
    detector.run(Kind::Quiet, false, end);
    detector.run(Kind::Cancellation, false, end);
    detector.events.sort_by_key(|item| item.start);
    Ok((meter.snapshot(true)?, history, detector.events))
}
