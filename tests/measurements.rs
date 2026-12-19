use audio_analyzer::{
    Clip, Error, Format, Frame,
    analysis::{FLOOR_DB, FftSize, Kind, Overview, Reading, estimate, inspect},
    demo::Demo,
};
use std::f64::consts::TAU;

fn close(a: f32, b: f32, tolerance: f32) {
    assert!(
        a.is_finite() && (a - b).abs() <= tolerance,
        "{a} != {b} ±{tolerance}"
    );
}

fn measure(rate: u32, stereo: bool, input: Vec<Frame>, n: usize) -> Reading {
    let clip = Clip::new(Format::new(rate, stereo).unwrap(), input).unwrap();
    inspect(&clip, clip.all(), FftSize::new(n).unwrap(), |_| true).unwrap()
}

fn sine(i: usize, rate: u32, hz: f64) -> f32 {
    (i as f64 * TAU * hz / rate as f64).sin() as f32
}

#[test]
fn calibrated_stereo_and_mono_are_three_lu_apart() {
    let rate = 48_000;
    let frames: Vec<_> = (0..rate as usize * 4)
        .map(|i| {
            let s = sine(i, rate, 1000.) * 10f32.powf(-18. / 20.);
            [s, s]
        })
        .collect();
    let stereo = measure(rate, true, frames.clone(), 8192);
    let mono = measure(rate, false, frames, 8192);
    close(stereo.levels.integrated_lufs.unwrap(), -18., 0.1);
    close(stereo.levels.short_term_lufs.unwrap(), -18., 0.1);
    close(stereo.levels.momentary_lufs.unwrap(), -18., 0.1);
    close(mono.levels.integrated_lufs.unwrap(), -21.01, 0.1);
    close(stereo.levels.channels[1].rms_dbfs, -21.0103, 0.001);
    close(stereo.levels.true_peak(), -18., 0.15);
    close(stereo.levels.correlation.unwrap(), 1., 1e-6);
    close(stereo.levels.mono_change_db.unwrap(), 0., 1e-6);
    close(stereo.peaks[0].hz, 1000., 0.2);
    close(stereo.peaks[0].dbfs, -18., 0.22);
    assert!(
        stereo.alignment.is_none(),
        "periodic tone should be ambiguous"
    );
    assert!(mono.levels.correlation.is_none());
    assert!(mono.spectrum.bins.iter().all(|b| b.transfer.is_none()));
}

#[test]
fn every_fft_size_and_rate_calibrates_dc_nyquist_and_h1() {
    for (i, size) in FftSize::OPTIONS.iter().enumerate() {
        let rate = [8000, 44100, 48000, 96000, 192000, 384000][i];
        let n = size.get();
        let frames = (0..2 * n)
            .map(|i| {
                let angle = TAU * (i % n) as f64 * 50. / n as f64;
                let a = (angle.sin() * 0.5) as f32;
                let b = ((angle - TAU / 4.).sin() * 0.25) as f32;
                [0.25 + a + if i % 2 == 0 { 0.125 } else { -0.125 }, b]
            })
            .collect();
        let reading = measure(rate, true, frames, n);
        let bins = &reading.spectrum.bins;
        close(bins[0].db[0], -12.0412, 0.001);
        close(bins[n / 2].db[0], -18.0618, 0.001);
        close(bins[50].db[0], -6.0206, 0.001);
        let h1 = bins[50].transfer.unwrap();
        close(h1.gain_db, -6.0206, 0.001);
        close(h1.phase_deg, -90., 0.001);
        close(h1.coherence, 1., 1e-5);
        assert!(reading.spectrum.at(-1.).is_none());
        assert!(reading.spectrum.at(f32::NAN).is_none());
    }
}

#[test]
fn silence_and_short_selections_do_not_claim_results() {
    for n in [1, 5, 2048, 4097, 24000] {
        let r = measure(48000, true, vec![[0.; 2]; n], 4096);
        assert_eq!(r.levels.channels[0].peak_dbfs, FLOOR_DB);
        assert!(r.levels.integrated_lufs.is_none());
        assert!(r.levels.correlation.is_none());
        assert!(r.levels.mono_change_db.is_none());
        assert!(r.alignment.is_none());
        assert!(r.peaks.is_empty());
        assert!(
            r.spectrum
                .bins
                .iter()
                .all(|b| b.db == [FLOOR_DB; 2] && b.transfer.is_none())
        );
        assert_eq!(!r.findings.is_empty(), n >= 14400);
        assert!(r.map.columns.iter().flatten().all(|&c| c == 0));
    }
    let r = measure(44100, true, vec![[0.25, -0.25]; 50], 2048);
    assert!(r.levels.momentary_lufs.is_none());
    assert!(r.levels.integrated_lufs.is_none());
    assert!(r.spectrum.bins.iter().all(|b| b.transfer.is_none()));
}

#[test]
fn fractional_true_peak_is_above_sample_peak() {
    let frames = (0..48000)
        .map(|i| {
            let s = ((i as f64 + 0.5) * TAU / 4.).sin() as f32;
            [s, -s]
        })
        .collect();
    let reading = measure(48000, true, frames, 4096);
    close(reading.levels.peak().peak_dbfs, -3.0103, 0.01);
    assert!(reading.levels.true_peak() > -0.3);
    close(reading.levels.mono_change_db.unwrap(), FLOOR_DB, 0.01);
    assert_eq!(reading.findings[0].kind, Kind::Cancellation);
}

#[test]
fn estimate_both_signs_and_inverted_polarity() {
    let clip = Demo::Response.render();
    let result = inspect(&clip, clip.all(), FftSize::default(), |_| true).unwrap();
    let alignment = result.alignment.unwrap();
    assert_eq!(alignment.lag_frames, 156);
    close(alignment.lag_ms, 3.25, 0.001);
    assert!(alignment.strength > 0.8);
    let reversed: Vec<Frame> = clip.frames().iter().map(|v| [-v[1], v[0]]).collect();
    let reverse = estimate(clip.format(), &reversed, 0).unwrap();
    assert_eq!(reverse.lag_frames, -156);
    assert!(reverse.strength < -0.8);
    assert!(
        result
            .spectrum
            .at(1000.)
            .unwrap()
            .transfer
            .unwrap()
            .coherence
            > 0.95
    );
}

#[test]
fn a_late_impulse_pair_has_the_same_delay_in_a_full_track_and_a_selection() {
    let format = Format::new(48000, true).unwrap();
    let mut frames = vec![[0.; 2]; 240_000];
    frames[144_000][0] = 0.75;
    frames[144_156][1] = 0.5;
    for range in [0..frames.len(), 129_600..158_400] {
        let found = estimate(format, &frames[range.clone()], range.start).unwrap();
        assert_eq!(found.lag_frames, 156);
        assert!(found.strength > 0.99);
        assert!(found.window_start <= 144_000);
        assert!(found.window_start + found.window_frames > 144_156);
    }

    // The last partial hop must still be searched. A constant offset in
    // both channels should not win over a much smaller final transient.
    frames.fill([0.25, -0.5]);
    frames[239_981][0] += 0.0625;
    frames[239_900][1] -= 0.0625;
    let found = estimate(format, &frames, 0).unwrap();
    assert_eq!(found.lag_frames, -81);
    assert!(found.strength < -0.99);
    assert_eq!(found.window_start + found.window_frames, frames.len());
}

#[test]
fn absolute_timestamps_survive_region_measurement() {
    let clip = Demo::Faults.render();
    let rate = clip.format().rate() as usize;
    let result = inspect(&clip, rate..14 * rate, FftSize::default(), |_| true).unwrap();
    let findings = &result.findings;
    let over = findings.iter().find(|x| x.kind == Kind::FullScale).unwrap();
    assert!((2 * rate..2 * rate + rate / 6).contains(&over.start));
    let phase = findings
        .iter()
        .find(|x| x.kind == Kind::Cancellation)
        .unwrap();
    assert_eq!(phase.start, 5 * rate);
    assert_eq!(phase.end, 9 * rate);
    let quiet = findings.iter().find(|x| x.kind == Kind::Quiet).unwrap();
    assert_eq!((quiet.start, quiet.end), (12 * rate, 13 * rate));
    assert!(result.levels.peak().peak_frame >= 2 * rate);
    assert_eq!(result.history.last().unwrap().end, 14 * rate);
}

#[test]
fn rejected_input_and_cancellation_are_errors() {
    assert!(FftSize::new(511).is_err());
    assert!(FftSize::new(65536).is_err());
    let clip = Clip::new(Format::new(8000, false).unwrap(), vec![[0.; 2]; 80_000]).unwrap();
    for threshold in [0., 0.1, 0.5, 0.99] {
        let result = inspect(&clip, clip.all(), FftSize::default(), |p| p < threshold);
        assert!(matches!(result, Err(Error::Cancelled)));
    }
}

#[test]
fn no_non_finite_results_on_huge_or_repaired_samples() {
    let mut frames = vec![[4., 8.]; 50_000];
    frames[21] = [f32::MAX, f32::NAN];
    frames[200] = [f32::NEG_INFINITY, 1e6];
    let r = measure(44100, true, frames, 4096);
    close(r.levels.channels[0].peak_dbfs, 12.0412, 0.001);
    assert!(
        r.spectrum
            .bins
            .iter()
            .all(|b| b.db.iter().all(|d| d.is_finite()))
    );
    assert!(r.spectrum.bins.iter().filter_map(|b| b.transfer).all(|t| {
        t.gain_db.is_finite() && t.phase_deg.is_finite() && (0.0..=1.0).contains(&t.coherence)
    }));
}

#[test]
fn waveform_preserves_peaks_and_boundaries() {
    let mut frames = vec![[0.; 2]; 2049];
    frames[256][0] = 0.7;
    frames[2000][1] = -0.3;
    let overview = Overview::build(&frames);
    for start in [0, 1, 255, 256, 257, 512, 1999] {
        for end in [256, 257, 512, 1025, 2000, 2001, 2049] {
            if start >= end {
                continue;
            }
            let a = overview.envelope(&frames, start, end);
            let b = audio_analyzer::analysis::Envelope::measure(&frames[start..end]);
            assert_eq!(a.min, b.min);
            assert_eq!(a.max, b.max);
        }
    }
}
