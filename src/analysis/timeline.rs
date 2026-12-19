//! Compact time-domain and spectrogram summaries shared by the plots.
use crate::{Format, Frame};

use super::spectrum::{FftSize, power_db};

pub const BANDS: usize = 384;
pub const MAX_COLUMNS: usize = 2048;
pub const LOW_HZ: f32 = 20.0;

pub fn high_hz(format: Format) -> f32 {
    (format.rate() as f32 * 0.5).min(20_000.)
}

/// The lowest row starts at 20 Hz. The highest ends at 20 kHz or Nyquist.
/// Time is column-major so that appending or coalescing a frame is cheap.
pub type Column = [u8; BANDS];

pub fn color_db(code: u8) -> f32 {
    f32::from(code) * 120. / 255. - 120.
}

pub(crate) struct LogScale(Vec<(usize, usize, f32)>);

impl LogScale {
    pub(crate) fn new(format: Format, size: FftSize) -> Self {
        let ratio = high_hz(format) / LOW_HZ;
        let bin = format.rate() as f32 / size.get() as f32;
        let at = |row: f32| LOW_HZ * ratio.powf(row / BANDS as f32) / bin;
        Self(
            (0..BANDS)
                .map(|row| {
                    let first = at(row as f32).ceil() as usize;
                    // The final bucket includes its upper bound, especially
                    // Nyquist in files sampled at or below 40 kHz.
                    let end = if row + 1 == BANDS {
                        (high_hz(format) / bin).floor() as usize + 1
                    } else {
                        at((row + 1) as f32).ceil() as usize
                    }
                    .min(size.get() / 2 + 1);
                    let center = at(row as f32 + 0.5).min((size.get() / 2) as f32);
                    (first, end, center)
                })
                .collect(),
        )
    }

    pub(crate) fn project(&self, powers: &[f32], column: &mut Column) {
        for (code, &(first, end, center)) in column.iter_mut().zip(&self.0) {
            // Keep the strongest bin and time slice. If the band is narrower
            // than a bin, linearly interpolate power for the display only.
            let peak = if first < end {
                powers[first..end].iter().copied().fold(0., f32::max)
            } else {
                // Below the first positive bin, neither DC nor an extrapolated
                // copy of that bin describes energy in this display band.
                if center < 1. {
                    continue;
                }
                let i = center.floor() as usize;
                let a = powers[i];
                let b = powers[(i + 1).min(powers.len() - 1)];
                a + (b - a) * center.fract()
            };
            let value = (power_db(peak.into()) + 120.) * (255. / 120.);
            *code = (*code).max(value.round() as u8);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Spectrogram {
    pub columns: Vec<Column>,
    /// Fraction of the displayed interval covered by half an FFT window.
    pub margin: f32,
}

impl Spectrogram {
    pub(crate) fn new(windows: usize, size: FftSize, length: usize) -> Self {
        Self {
            columns: vec![[0; BANDS]; windows.min(MAX_COLUMNS)],
            margin: (size.get() as f32 * 0.5 / length as f32).min(0.5),
        }
    }

    /// Normalized time → horizontal texture coordinate, including the partial
    /// coverage before the first window center and after the last.
    pub fn uv(&self, time: f32) -> f32 {
        let width = self.columns.len() as f32;
        if width <= 1. || self.margin >= 0.5 {
            return 0.5;
        }
        let x = ((time - self.margin) / (1. - 2. * self.margin)).clamp(0., 1.);
        (0.5 + x * (width - 1.)) / width
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Envelope {
    pub min: Frame,
    pub max: Frame,
}

impl Envelope {
    pub fn measure(frames: &[Frame]) -> Self {
        let mut value = Envelope::default();
        for f in frames {
            value.min[0] = value.min[0].min(f[0]);
            value.min[1] = value.min[1].min(f[1]);
            value.max[0] = value.max[0].max(f[0]);
            value.max[1] = value.max[1].max(f[1]);
        }
        value
    }

    pub fn include(&mut self, other: Self) {
        for i in 0..2 {
            self.min[i] = self.min[i].min(other.min[i]);
            self.max[i] = self.max[i].max(other.max[i]);
        }
    }
}

/// A two-level peak index. Exact edge samples when zoomed, O(N / 256) for
/// the full overview, independent of how many audio samples fit in a pixel.
pub const BLOCK: usize = 256;

#[derive(Debug)]
pub struct Overview(Vec<Envelope>);

impl Overview {
    pub fn build(frames: &[Frame]) -> Self {
        Self(frames.chunks(BLOCK).map(Envelope::measure).collect())
    }

    pub fn envelope(&self, frames: &[Frame], start: usize, end: usize) -> Envelope {
        if start >= end || end > frames.len() {
            return Envelope::default();
        }
        let first = start.div_ceil(BLOCK);
        let last = end / BLOCK;
        if first >= last || last > self.0.len() {
            return Envelope::measure(&frames[start..end]);
        }
        let mut result = Envelope::measure(&frames[start..first * BLOCK]);
        for v in &self.0[first..last] {
            result.include(*v);
        }
        result.include(Envelope::measure(&frames[last * BLOCK..end]));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn map_never_extrapolates_dc_or_first_bin_into_unmeasured_bands() {
        let scale = LogScale::new(
            Format::new(384000, true).unwrap(),
            FftSize::new(1024).unwrap(),
        );
        let mut power = [0.; 513];
        power[0] = 1.;
        power[1] = 0.25;
        let mut column = [0; BANDS];
        scale.project(&power, &mut column);
        // 20 to 300 Hz is below the first positive bin at 375 Hz.
        assert!(column[..150].iter().all(|x| *x == 0));
        assert_eq!(column.iter().copied().max(), Some(242));
    }

    #[test]
    fn map_includes_nyquist_and_keeps_the_loudest_observation() {
        for size in FftSize::OPTIONS {
            let scale = LogScale::new(Format::new(8000, false).unwrap(), size);
            let mut power = vec![0.; size.get() / 2 + 1];
            *power.last_mut().unwrap() = 1.;
            let mut column = [0; BANDS];
            scale.project(&power, &mut column);
            power.fill(0.);
            scale.project(&power, &mut column);
            assert_eq!(column[BANDS - 1], 255);
            assert!(column[..BANDS - 1].iter().all(|x| *x == 0));
        }
    }
}
