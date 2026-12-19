//! Built-in offline scenes. The output is never routed to speakers on load.
//! All notes, envelopes, percussion and noise are generated here.

use std::f32::consts::TAU;

use crate::{Clip, Format, Frame};

const RATE: usize = 48_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Demo {
    Nightfall,
    Faults,
    Response,
}

impl Demo {
    pub const ALL: [Self; 3] = [Self::Nightfall, Self::Faults, Self::Response];

    pub fn title(self) -> &'static str {
        match self {
            Self::Nightfall => "Nightfall",
            Self::Faults => "Signal Check",
            Self::Response => "Studio Monitor",
        }
    }

    pub fn render(self) -> Clip {
        let frames = match self {
            Self::Nightfall => music(),
            Self::Faults => {
                let mut frames = music();
                for (i, pair) in frames.iter_mut().enumerate() {
                    // Deliberate short overloads, polarity reversal, and dropout.
                    match i {
                        _ if (2 * RATE..2 * RATE + RATE / 6).contains(&i) => {
                            *pair = pair.map(|v| (v * 4.5).clamp(-1., 1.));
                        }
                        _ if (5 * RATE..9 * RATE).contains(&i) => pair[1] = -pair[0],
                        _ if (12 * RATE..13 * RATE).contains(&i) => *pair = [0.; 2],
                        _ => {}
                    }
                }
                frames
            }
            Self::Response => response(),
        };
        Clip::new(Format::new(RATE as u32, true).unwrap(), frames).unwrap()
    }
}

struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / 2_147_483_648. - 1.
    }
}

/// An intentionally simple, reproducible measurement fixture. The right
/// channel has a 156-sample direct path, two reflections and a gentle HF rolloff.
fn response() -> Vec<Frame> {
    let mut noise = Noise(73);
    let mut audio = vec![[0.; 2]; 8 * RATE];
    let mut low = 0.;
    for i in 0..audio.len() {
        let t = i as f32 / RATE as f32;
        let x = noise.next() * 0.48 * (t * 50.).min(1.) * ((8. - t) * 50.).min(1.);
        let sample = |delay: usize| if i >= delay { audio[i - delay][0] } else { 0. };
        let y = sample(156) * 0.62 + sample(173) * 0.1 - sample(239) * 0.08;
        low += 0.74 * (y - low);
        audio[i] = [x, low + 0.001 * noise.next()];
    }
    audio
}

fn note(midi: u8) -> f32 {
    TAU * 440. * ((midi as f32 - 69.) / 12.).exp2()
}

fn music() -> Vec<Frame> {
    // Eight bars at 120 BPM. Keep the synthesis deterministic for UI tests.
    let chords = [
        [38, 57, 60, 65, 69],
        [34, 53, 57, 62, 65],
        [41, 57, 60, 64, 67],
        [36, 55, 58, 62, 64],
    ];
    let mut rng = Noise(0x5215909);
    let mut audio = vec![[0.; 2]; 16 * RATE];
    let mut previous = 0.;
    for (bar, out) in audio.chunks_mut(RATE * 2).enumerate() {
        let chord = chords[bar % 4].map(note);
        for (step, chunk) in out.chunks_mut(RATE / 4).enumerate() {
            let lead = chord[[1, 3, 4, 2, 3, 1, 4, 2][step]] * if bar >= 4 { 2. } else { 1. };
            let accent = [1., 0.5, 0.74, 0.45, 0.98, 0.67, 0.86, 0.43][step];
            let bass = if step == 7 { 1.5 } else { 1. } * chord[0];
            for (i, frame) in chunk.iter_mut().enumerate() {
                let t = i as f32 / RATE as f32;
                let beat_t = t + (step % 2) as f32 * 0.25;
                let bar_t = t + step as f32 * 0.25;
                let p = lead * t;
                let pluck = (p.sin() + (2. * p).sin() * 0.32 + (4.01 * p).sin() * 0.12)
                    * (-16. * t).exp()
                    * (t * 500.).min(1.)
                    * accent;
                let kick = (TAU * (46. * beat_t + 2.4 * (1. - (-38. * beat_t).exp()))).sin()
                    * (-14. * beat_t).exp();
                let raw = rng.next();
                let hat = (raw - previous) * (-36. * t).exp();
                previous = raw;
                let snare = if step % 4 == 2 {
                    (raw + (TAU * 178. * t).sin() * 0.35) * (-17. * t).exp()
                } else {
                    0.
                };
                let sub = ((bass * t).sin() + (2. * bass * t).sin() * 0.25)
                    * (t * 60.).min(1.)
                    * ((0.25 - t) * 80.).min(1.);
                let rhythm = match bar {
                    0 => 0.72,
                    3 => 0.18,
                    7 if step >= 4 => 0.32,
                    _ => 1.,
                };
                let bass_gate = (0.25 + 0.75 * accent) * (-4.1 * t).exp();
                let center = sub * 0.26 * bass_gate + rhythm * (kick * 0.48 + snare * 0.20);
                for (side, sample) in frame.iter_mut().enumerate() {
                    let detune = if side == 0 { 0.998 } else { 1.002 };
                    let pad: f32 = chord[1..].iter().map(|f| (f * detune * bar_t).sin()).sum();
                    let pan = if side == (step % 2) { 1. } else { 0.47 };
                    *sample = center
                        + pad * 0.056 * (std::f32::consts::FRAC_PI_2 * bar_t).sin()
                        + pluck * 0.26 * pan
                        + hat * 0.067 * pan * rhythm;
                }
            }
        }
    }
    // Cross-fed dotted-eighth echo with a low-pass on each repeat.
    let mut echo = [0.; 2];
    for i in 0..audio.len() {
        if i >= 3 * RATE / 8 {
            let pair = audio[i - 3 * RATE / 8];
            for ch in 0..2 {
                echo[ch] += 0.32 * (pair[1 - ch] - echo[ch]);
                audio[i][ch] += echo[ch] * 0.23;
            }
        }
        let bridge = match i as f32 / RATE as f32 {
            t if t < 1.0 => 0.50 + 0.50 * t,
            t if (6.0..7.4).contains(&t) => 1. - (t - 6.) * 0.44,
            t if (7.4..8.0).contains(&t) => 0.384 + (t - 7.4) * (0.616 / 0.6),
            _ => 1.,
        };
        let fade = bridge
            * ((audio.len() - i) as f32 / (RATE as f32 * 0.8)).min(1.)
            * (i as f32 / 192.).min(1.);
        audio[i] = audio[i].map(|x| (1.35 * x).tanh() * 0.9 * fade);
    }
    audio
}
