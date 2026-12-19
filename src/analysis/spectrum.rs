use std::sync::Arc;

use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex32};
use serde::Serialize;

use crate::{Error, Format, Frame, Result};

/// Power of two with bounded planning and memory costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FftSize(usize);

impl FftSize {
    pub const OPTIONS: [Self; 6] = [
        Self(1024),
        Self(2048),
        Self(4096),
        Self(8192),
        Self(16384),
        Self(32768),
    ];

    pub fn new(size: usize) -> Result<Self> {
        Self::OPTIONS
            .into_iter()
            .find(|s| s.0 == size)
            .ok_or(Error::FftSize)
    }

    pub fn get(self) -> usize {
        self.0
    }
}

impl Default for FftSize {
    fn default() -> Self {
        Self(8192)
    }
}

pub const FLOOR_DB: f32 = -160.;

pub(crate) fn power_db(power: f64) -> f32 {
    (10. * power.max(1e-16).log10()) as f32
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Transfer {
    pub gain_db: f32,
    pub phase_deg: f32,
    pub coherence: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Bin {
    pub db: [f32; 2],
    /// H1, reference L → measurement R. Absent for mono, insufficient
    /// averaging, or insufficient excitation. Never manufacture coherence=1.
    pub transfer: Option<Transfer>,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Peak {
    pub hz: f32,
    pub dbfs: f32,
    pub channel: usize,
}

#[derive(Clone, Debug)]
pub struct Spectrum {
    pub format: Format,
    pub size: FftSize,
    pub windows: usize,
    pub bins: Vec<Bin>,
}

impl Spectrum {
    pub fn bin_hz(&self) -> f32 {
        self.format.rate() as f32 / self.size.0 as f32
    }

    pub fn at(&self, hz: f32) -> Option<&Bin> {
        if hz < 0. || !hz.is_finite() || hz > self.format.rate() as f32 * 0.5 {
            return None;
        }
        self.bins.get((hz / self.bin_hz()).round() as usize)
    }

    /// Three-point log-amplitude interpolation at distinct local maxima.
    /// Does not label the loudest partial as a fundamental or a pitch estimate.
    pub fn peaks(&self, count: usize) -> Vec<Peak> {
        let step = self.bin_hz();
        let mut peaks = Vec::<Peak>::new();
        for (index, w) in self.bins.windows(3).enumerate() {
            let k = index + 1;
            let c = usize::from(w[1].db[1] > w[1].db[0] && self.format.stereo());
            let (a, b, d) = (w[0].db[c], w[1].db[c], w[2].db[c]);
            if b < -120. || b <= a || b < d {
                continue;
            }
            let offset = 0.5 * (a - d) / ((a - b) + (d - b));
            let hz = (k as f32 + offset) * step;
            if !(20.0..=20_000.).contains(&hz) {
                continue;
            }
            let dbfs = b - 0.25 * (a - d) * offset;
            let position = peaks.partition_point(|p| p.dbfs >= dbfs);
            if position < count {
                peaks.insert(
                    position,
                    Peak {
                        hz,
                        dbfs,
                        channel: c + 1,
                    },
                );
                peaks.truncate(count);
            }
        }
        peaks
    }
}

/// Ordered complex cross power E[conj(L) R] and two autopowers.
/// Accumulate in f64 so a long offline integration keeps quiet contributions.
#[derive(Default, Clone, Copy)]
struct Power {
    left: f64,
    right: f64,
    re: f64,
    im: f64,
}

impl Power {
    fn bin(self, scale: f64, transfer: bool) -> Bin {
        let l = self.left * scale;
        let r = self.right * scale;
        let cross = self.re * self.re + self.im * self.im;
        let transfer = (transfer && l > 1e-13 && r > 1e-15 && cross > 0.).then(|| Transfer {
            gain_db: (10. * (cross / (self.left * self.left)).log10()) as f32,
            phase_deg: self.im.atan2(self.re).to_degrees() as f32,
            coherence: (cross / (self.left * self.right)).clamp(0., 1.) as f32,
        });
        Bin {
            db: [power_db(l), power_db(r)],
            transfer,
        }
    }
}

/// Reusable transform. The hot path only writes preallocated memory. An
/// offline measurement uses equal weights; live updates use a time constant.
pub(crate) struct Transform {
    plan: Arc<dyn RealToComplex<f32>>,
    scratch: Vec<Complex32>,
    input: Vec<f32>,
    left: Vec<Complex32>,
    right: Vec<Complex32>,
    window: Vec<f32>,
    sums: Vec<Power>,
    pub(crate) latest: Vec<f32>,
    size: FftSize,
    format: Format,
    weight: f64,
    windows: usize,
}

impl Transform {
    pub(crate) fn new(format: Format, size: FftSize, length: usize) -> Self {
        let n = size.get();
        let length = length.min(n);
        let plan = RealFftPlanner::new().plan_fft_forward(n);
        // Midpoint Hann for short zero-padded selections, periodic Hann for
        // full windows. Divide by the actual coherent gain, including N=1.
        let half = if length == n { 0. } else { 0.5 };
        let mut window: Vec<f32> = (0..length)
            .map(|i| {
                let angle = std::f64::consts::TAU * (i as f64 + half) / length as f64;
                (0.5 - 0.5 * angle.cos()) as f32
            })
            .collect();
        let norm = 2. / window.iter().map(|&v| f64::from(v)).sum::<f64>();
        for value in &mut window {
            *value *= norm as f32;
        }
        Self {
            input: plan.make_input_vec(),
            left: plan.make_output_vec(),
            right: plan.make_output_vec(),
            scratch: plan.make_scratch_vec(),
            plan,
            window,
            sums: vec![Power::default(); n / 2 + 1],
            latest: vec![0.; n / 2 + 1],
            size,
            format,
            weight: 0.,
            windows: 0,
        }
    }

    pub(crate) fn push(&mut self, frames: &[Frame], decay: f64) {
        debug_assert_eq!(frames.len(), self.window.len());
        for channel in 0..self.format.channels() {
            for ((dst, w), frame) in self.input.iter_mut().zip(&self.window).zip(frames) {
                *dst = frame[channel] * w;
            }
            self.input[self.window.len()..].fill(0.);
            let output = if channel == 0 {
                &mut self.left
            } else {
                &mut self.right
            };
            self.plan
                .process_with_scratch(&mut self.input, output, &mut self.scratch)
                .expect("FFT buffers match the plan");
        }
        for (k, (sum, latest)) in self.sums.iter_mut().zip(&mut self.latest).enumerate() {
            // DC and Nyquist have no conjugate partners.
            let factor = if k == 0 || k == self.size.0 / 2 {
                0.25
            } else {
                1.
            };
            let l = self.left[k];
            let r = if self.format.stereo() {
                self.right[k]
            } else {
                l
            };
            let lp = f64::from(l.norm_sqr()) * factor;
            let rp = f64::from(r.norm_sqr()) * factor;
            let cross = l.conj() * r;
            sum.left = sum.left * decay + lp;
            sum.right = sum.right * decay + rp;
            sum.re = sum.re * decay + f64::from(cross.re) * factor;
            sum.im = sum.im * decay + f64::from(cross.im) * factor;
            *latest = lp.max(rp) as f32;
        }
        self.weight = self.weight * decay + 1.;
        self.windows += 1;
    }

    pub(crate) fn snapshot(&self) -> Spectrum {
        let transfer = self.format.stereo() && self.windows >= 3;
        let scale = 1. / self.weight.max(1.);
        Spectrum {
            size: self.size,
            format: self.format,
            windows: self.windows,
            bins: self.sums.iter().map(|s| s.bin(scale, transfer)).collect(),
        }
    }
}
