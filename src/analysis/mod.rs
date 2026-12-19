//! File and live measurements share the same dB scale, FFT, meter and timebase.

mod alignment;
mod meter;
mod spectrum;
mod timeline;

use std::ops::Range;

use crate::{Clip, Error, Result};

pub use alignment::{Alignment, estimate};
pub use meter::{Channel, Finding, HistoryPoint, Kind, Levels, stereo_correlation};
pub use spectrum::{Bin, FLOOR_DB, FftSize, Peak, Spectrum, Transfer};
pub use timeline::{BANDS, Column, Envelope, LOW_HZ, Overview, Spectrogram, color_db, high_hz};

#[cfg(feature = "devices")]
pub(crate) use meter::Meter;
pub(crate) use spectrum::Transform;
pub(crate) use timeline::LogScale;

/// A self-contained measurement. A selection is analyzed from scratch,
/// including filter state, waveform offsets, event boundaries and gating.
#[derive(Debug)]
pub struct Reading {
    pub region: Range<usize>,
    pub levels: Levels,
    pub spectrum: Spectrum,
    pub map: Spectrogram,
    pub history: Vec<HistoryPoint>,
    pub findings: Vec<Finding>,
    pub alignment: Option<Alignment>,
    pub peaks: Vec<Peak>,
}

pub fn inspect(
    clip: &Clip,
    region: Range<usize>,
    size: FftSize,
    mut progress: impl FnMut(f32) -> bool,
) -> Result<Reading> {
    let frames = clip.region(region.clone())?;
    let format = clip.format();
    let (levels, history, findings) =
        meter::measure(format, frames, region.start, |p| progress(0.48 * p))?;
    let n = size.get().min(frames.len());
    let mut transform = Transform::new(format, size, n);
    let scale = LogScale::new(format, size);
    // Space full windows uniformly, including both ends. Use a single
    // coherent-gain-corrected window when the region is shorter than the FFT.
    let last = frames.len() - n;
    let windows = last.div_ceil(size.get() / 2) + 1;
    let mut map = Spectrogram::new(windows, size, frames.len());
    let width = map.columns.len();
    for index in 0..windows {
        if index % 8 == 0 && !progress(0.48 + 0.5 * index as f32 / windows as f32) {
            return Err(Error::Cancelled);
        }
        let start = (index as u64 * last as u64 / (windows - 1).max(1) as u64) as usize;
        transform.push(&frames[start..start + n], 1.);
        scale.project(&transform.latest, &mut map.columns[index * width / windows]);
    }
    if !progress(0.98) {
        return Err(Error::Cancelled);
    }
    let spectrum = transform.snapshot();
    let peaks = spectrum.peaks(8);
    let alignment = estimate(format, frames, region.start);
    if !progress(1.) {
        return Err(Error::Cancelled);
    }
    Ok(Reading {
        region,
        levels,
        spectrum,
        map,
        history,
        findings,
        alignment,
        peaks,
    })
}
