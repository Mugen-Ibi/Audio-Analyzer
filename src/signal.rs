use std::{ops::Range, sync::Arc};

use serde::Serialize;

use crate::{Error, Result};

/// Two simultaneous samples. A mono frame repeats channel 1 internally, but
/// metering, export and analysis treat it as exactly one channel.
pub type Frame = [f32; 2];

/// 512 MiB of decoded pairs per clip, independent of the container's metadata.
pub const MAX_FRAMES: usize = 1 << 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Format {
    rate: u32,
    stereo: bool,
}

impl Format {
    pub fn new(rate: u32, stereo: bool) -> Result<Self> {
        if !(8_000..=384_000).contains(&rate) {
            return Err(Error::Rate(rate));
        }
        Ok(Self { rate, stereo })
    }

    pub fn rate(self) -> u32 {
        self.rate
    }

    pub fn stereo(self) -> bool {
        self.stereo
    }

    pub fn channels(self) -> usize {
        if self.stereo { 2 } else { 1 }
    }

    pub fn seconds(self, frames: usize) -> f64 {
        frames as f64 / f64::from(self.rate)
    }
}

/// Zero-based source channel indices. An omitted second channel means mono.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Route {
    left: usize,
    right: Option<usize>,
}

impl Route {
    pub fn new(left: usize, right: Option<usize>, channels: usize) -> Result<Self> {
        if left >= channels || right.is_some_and(|r| r >= channels || r == left) {
            return Err(Error::Channels(channels));
        }
        Ok(Self { left, right })
    }

    /// Parse one or two one-based channel numbers, e.g. "2" or "3,4".
    /// Reject extra entries rather than silently switching the measured pair.
    pub fn parse(selection: &str, channels: usize) -> Result<Self> {
        let index = |text: &str| {
            text.trim()
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(1))
                .ok_or(Error::Channels(channels))
        };
        let (left, right) = match selection.split_once(',') {
            Some((l, r)) => (index(l)?, Some(index(r)?)),
            None => (index(selection)?, None),
        };
        Self::new(left, right, channels)
    }

    pub fn first(channels: usize) -> Result<Self> {
        Self::new(0, (channels > 1).then_some(1), channels)
    }

    pub fn left(self) -> usize {
        self.left
    }

    pub fn right(self) -> Option<usize> {
        self.right
    }

    pub fn validate(self, channels: usize) -> Result<Self> {
        Self::new(self.left, self.right, channels)
    }

    pub fn format(self, rate: u32) -> Result<Format> {
        Format::new(rate, self.right.is_some())
    }

    pub(crate) fn pair(self, channels: &[f32]) -> Frame {
        [
            channels[self.left],
            channels[self.right.unwrap_or(self.left)],
        ]
    }
}

/// Immutable, cheaply shared audio. Construction establishes all invariants for
/// the FFT, meters, playback and viewport. Never trust a container's frame count.
#[derive(Debug, Clone)]
pub struct Clip {
    format: Format,
    frames: Arc<Vec<Frame>>,
    repaired: usize,
}

impl Clip {
    pub fn new(format: Format, mut frames: Vec<Frame>) -> Result<Self> {
        match frames.len() {
            0 => return Err(Error::Empty),
            n if n > MAX_FRAMES => return Err(Error::TooLong),
            _ => {}
        }
        let repaired = sanitize(format, &mut frames);
        Ok(Self {
            format,
            frames: Arc::new(frames),
            repaired,
        })
    }

    pub fn format(&self) -> Format {
        self.format
    }

    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    pub fn all(&self) -> Range<usize> {
        0..self.frames.len()
    }

    pub fn region(&self, range: Range<usize>) -> Result<&[Frame]> {
        self.frames
            .get(range)
            .filter(|r| !r.is_empty())
            .ok_or(Error::Range)
    }

    /// Convert seconds to a half-open interval rounded to the nearest frame.
    /// Non-finite and out-of-bounds times are rejected before integer casts.
    pub fn time_range(&self, from: f64, to: Option<f64>) -> Result<Range<usize>> {
        let frame = |t: f64| {
            if !t.is_finite() || t < 0. || t > self.duration() {
                return Err(Error::Range);
            }
            Ok((t * f64::from(self.format.rate())).round() as usize)
        };
        let region = frame(from)?..frame(to.unwrap_or_else(|| self.duration()))?;
        self.region(region.clone())?;
        Ok(region)
    }

    pub fn duration(&self) -> f64 {
        self.format.seconds(self.frames.len())
    }

    pub fn repaired(&self) -> usize {
        self.repaired
    }
}

/// Preserve ordinary overs. Limit extreme corrupt floats before any products,
/// filters or FFTs; 120 dB above full scale is outside the useful input domain.
pub(crate) fn sanitize(format: Format, frames: &mut [Frame]) -> usize {
    let mut count = 0;
    for frame in frames {
        for value in &mut frame[..format.channels()] {
            if !value.is_finite() || value.abs() > 1e6 {
                *value = 0.;
                count += 1;
            }
        }
        if !format.stereo() {
            frame[1] = frame[0];
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mono_does_not_invent_a_second_channel() {
        let format = Route::first(1).unwrap().format(44_100).unwrap();
        let clip = Clip::new(format, vec![[2., f32::NAN], [f32::INFINITY, 1.]]).unwrap();
        assert_eq!(clip.frames(), &[[2., 2.], [0., 0.]]);
        assert_eq!(clip.repaired(), 1);
        assert_eq!(clip.format().channels(), 1);
    }

    #[test]
    fn invalid_routes_and_ranges_fail_closed() {
        assert!(Route::first(0).is_err());
        assert!(Route::new(1, Some(1), 2).is_err());
        assert!(Route::new(0, Some(usize::MAX), 2).is_err());
        let route = Route::new(2, Some(0), 3).unwrap();
        assert_eq!(route.pair(&[0.1, 0.2, 0.3]), [0.3, 0.1]);
        assert!(route.validate(2).is_err());
        assert!(Format::new(0, false).is_err());
        let f = Format::new(48_000, true).unwrap();
        assert!(Clip::new(f, vec![]).is_err());
        let clip = Clip::new(f, vec![[0.; 2]]).unwrap();
        assert!(clip.region(0..0).is_err());
        assert!(clip.region(1..usize::MAX).is_err());
    }
}
