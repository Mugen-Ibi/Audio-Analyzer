use realfft::RealFftPlanner;
use serde::Serialize;

use crate::{Format, Frame};

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Alignment {
    /// Positive when the measurement (right) arrives later.
    pub lag_frames: i32,
    pub lag_ms: f32,
    /// Signed correlation strength, normalized by full window energies.
    pub strength: f32,
    pub window_start: usize,
    pub window_frames: usize,
}

/// Linear cross-correlation, restricted to ±50 ms or a quarter window.
/// Search a high-energy excerpt. Reject periodic / ambiguous maxima instead
/// of presenting a spurious delay. The result is an estimate, never a clock.
pub fn estimate(format: Format, frames: &[Frame], offset: usize) -> Option<Alignment> {
    if !format.stereo() || frames.len() < 256 {
        return None;
    }
    let n = frames.len().min(65536);
    let last = frames.len() - n;
    let windows = last.div_ceil(n / 2).max(1);
    let mut best = 0;
    let mut energy = 0.;
    // A sparse pass avoids an additional full-rate scan on long shows.
    for i in 0..=windows {
        let start = (i as u64 * last as u64 / windows as u64) as usize;
        let mut sums = [0.; 2];
        for sample in frames[start..start + n].iter().step_by(11) {
            for ch in 0..2 {
                sums[ch] += f64::from(sample[ch]).powi(2);
            }
        }
        if sums[0] * sums[1] > energy {
            energy = sums[0] * sums[1];
            best = start;
        }
    }
    let source = &frames[best..best + n];
    let size = (2 * n).next_power_of_two();
    let mut planner = RealFftPlanner::new();
    let forward = planner.plan_fft_forward(size);
    let inverse = planner.plan_fft_inverse(size);
    let mut samples = forward.make_input_vec();
    let mut spectra = [forward.make_output_vec(), forward.make_output_vec()];
    let mut norm = 1.;
    for (channel, out) in spectra.iter_mut().enumerate() {
        let mean = source.iter().map(|s| f64::from(s[channel])).sum::<f64>() / n as f64;
        samples.fill(0.);
        let mut energy = 0.;
        for (dst, frame) in samples.iter_mut().zip(source) {
            *dst = frame[channel] - mean as f32;
            energy += f64::from(*dst).powi(2);
        }
        if energy < 1e-12 * n as f64 {
            return None;
        }
        norm *= energy.sqrt();
        forward.process(&mut samples, out).ok()?;
    }
    let [mut l, r] = spectra;
    for (x, y) in l.iter_mut().zip(r) {
        *x = x.conj() * y;
    }
    inverse.process(&mut l, &mut samples).ok()?;
    let limit = (n / 4).min(format.rate() as usize / 20) as i32;
    let at = |lag: i32| samples[lag.rem_euclid(size as i32) as usize] / (size as f64 * norm) as f32;
    let lag = (-limit..=limit).max_by(|&a, &b| at(a).abs().total_cmp(&at(b).abs()))?;
    let strength = at(lag).clamp(-1., 1.);
    if strength.abs() < 0.25 || lag.abs() == limit {
        return None;
    }
    let guard = (format.rate() / 12_000).max(2) as i32;
    let rival = (-limit..=limit)
        .filter(|&i| (i - lag).abs() > guard)
        .map(|i| at(i).abs())
        .fold(0., f32::max);
    if rival >= 0.9 * strength.abs() {
        return None;
    }
    Some(Alignment {
        lag_frames: lag,
        lag_ms: lag as f32 * 1000. / format.rate() as f32,
        strength,
        window_start: offset + best,
        window_frames: n,
    })
}
