//! The reference, both channel curves and the cursor use the same display
//! transform. None of this resampling changes the underlying measurements.

use super::{Axis, Pos2, pos2, y_at};

pub(super) struct Trace {
    smooth: usize,
    step: f32,
    levels: Vec<[f32; 2]>,
}

impl Trace {
    pub(super) fn cached(
        slot: &mut Option<Self>,
        step: f32,
        smooth: usize,
        bins: impl Iterator<Item = [f32; 2]>,
    ) -> &Self {
        if slot.as_ref().is_none_or(|t| t.smooth != smooth) {
            let mut levels: Vec<_> = bins.collect();
            if smooth > 0 {
                average(&mut levels, smooth);
            }
            *slot = Some(Self {
                smooth,
                step,
                levels,
            });
        }
        slot.as_ref().expect("trace was populated above")
    }

    pub(super) fn at(&self, hz: f32) -> Option<[f32; 2]> {
        let k = hz / self.step;
        if !k.is_finite() || k < 1. {
            return None;
        }
        let a = self.levels.get(k.floor() as usize)?;
        let b = self.levels.get(k.ceil() as usize)?;
        Some(std::array::from_fn(|c| a[c] + (b[c] - a[c]) * k.fract()))
    }

    pub(super) fn curve(&self, channel: Option<usize>, axis: Axis, floor: f32) -> Vec<Pos2> {
        let r = axis.bounds;
        let first = (axis.hz(r.left()) / self.step).floor().max(1.) as usize;
        let last = ((axis.hz(r.right()) / self.step).ceil() as usize).min(self.levels.len() - 1);
        let mut points = Vec::<Pos2>::new();
        for k in first..=last {
            let x = axis.x(k as f32 * self.step);
            let value = self.levels[k];
            let db = channel.map_or_else(|| value[0].max(value[1]), |c| value[c]);
            let y = y_at(r, db, floor, 0.).clamp(r.top(), r.bottom());
            if let Some(prev) = points.last_mut()
                && x.floor() == prev.x.floor()
            {
                prev.y = prev.y.min(y);
            } else {
                points.push(pos2(x, y));
            }
        }
        points
    }
}

/// Sum nonnegative powers in a binary tree. Subtracting two large cumulative
/// sums instead can erase low-level bands downstream of a very loud tone.
fn average(levels: &mut [[f32; 2]], divisions: usize) {
    let n = levels.len();
    let mut tree = vec![[0.; 2]; 2 * n];
    for (leaf, db) in tree[n..].iter_mut().zip(levels.iter()) {
        *leaf = db.map(|v| 10f64.powf(f64::from(v) * 0.1));
    }
    for i in (1..n).rev() {
        tree[i] = std::array::from_fn(|c| tree[i * 2][c] + tree[i * 2 + 1][c]);
    }
    let ratio = 2f32.powf(0.5 / divisions as f32);
    for (k, level) in levels.iter_mut().enumerate().skip(1) {
        let mut left = n + (k as f32 / ratio).ceil() as usize;
        let mut right = n + ((k as f32 * ratio).floor() as usize + 1).min(n);
        let count = right - left;
        if count <= 1 {
            continue;
        }
        let mut sum = [0f64; 2];
        let mut add = |i: usize| {
            sum[0] += tree[i][0];
            sum[1] += tree[i][1];
        };
        while left < right {
            if left % 2 == 1 {
                add(left);
                left += 1;
            }
            if right % 2 == 1 {
                right -= 1;
                add(right);
            }
            left /= 2;
            right /= 2;
        }
        *level = sum.map(|energy| (10. * (energy / count as f64).max(1e-16).log10()) as f32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn averaging_uses_power_and_preserves_the_noise_floor() {
        let mut bins = vec![[-148., -111.]; 1025];
        bins[10] = [50., 60.];
        bins[42][0] = 0.;
        average(&mut bins, 12);
        assert!((bins[42][0] + 4.7712).abs() < 0.001);
        assert_eq!(bins[550], [-148., -111.]);
        assert_eq!(bins[0], [-148., -111.]);
    }

    #[test]
    fn cursor_uses_matching_filters_and_refuses_out_of_band_values() {
        let samples = (0..1025).map(|k| [-(k % 87) as f32, -(k % 29) as f32]);
        let (mut a, mut b) = (None, None);
        let sound = Trace::cached(&mut a, 4., 12, samples.clone());
        let baseline = Trace::cached(&mut b, 4., 12, samples);
        for i in 1..1024 {
            let hz = i as f32 * 4. + 0.5;
            assert_eq!(sound.at(hz), baseline.at(hz));
        }
        assert_eq!(sound.at(1.), None);
        assert_eq!(sound.at(4097.), None);
    }
}
