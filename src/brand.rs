//! One vector mark for both the shell icon and the application chrome.

pub const MARK: [(f32, f32); 5] = [
    (0.39, 0.61),
    (0.22, 0.78),
    (0.05, 0.95),
    (0.17, 0.68),
    (0.34, 0.56),
];

pub fn rgba(size: usize) -> Vec<u8> {
    let n = size as f32;
    let mut pixels = Vec::with_capacity(size * size * 4);
    for y in 0..size {
        for x in 0..size {
            let (x, y) = ((x as f32 + 0.5) / n, (y as f32 + 0.5) / n);
            let corner = |v: f32| ((v - 0.5).abs() - 0.30).max(0.);
            let opacity = ((0.20 - corner(x).hypot(corner(y))) * n + 0.5).clamp(0., 1.);
            let mut ink = 0.0_f32;
            for (i, (a, b)) in MARK.into_iter().enumerate() {
                let cx = 0.5 + (i as f32 - 2.) * 0.152;
                let cy = y.clamp(0.13 + 0.74 * a, 0.13 + 0.74 * b);
                let coverage = ((0.049 - (x - cx).hypot(y - cy)) * n + 0.5).clamp(0., 1.);
                ink = ink.max(coverage);
            }
            for (dark, mint) in [(22., 87.), (26., 230.), (33., 191.)] {
                pixels.push((dark + (mint - dark) * ink).round() as u8);
            }
            pixels.push((opacity * 255.).round() as u8);
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    #[test]
    fn transparent_corners_and_solid_center_at_all_shell_sizes() {
        for size in [16, 24, 32, 48, 64, 128, 256] {
            let pixels = super::rgba(size);
            assert_eq!(pixels.len(), size * size * 4);
            assert_eq!(pixels[3], 0);
            let center = (size + 1) * size / 2 * 4;
            assert_eq!(pixels[center + 3], 255);
            assert!(pixels[center + 1] > 155);
        }
    }
}
