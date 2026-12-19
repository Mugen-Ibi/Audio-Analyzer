//! External integration check only. Sonde never invokes FFmpeg at runtime.
use std::{path::Path, process::Command};

use audio_analyzer::{
    analysis::{self, FftSize},
    media,
};

fn ffmpeg(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("ffmpeg")
        .current_dir(dir)
        .env("LC_ALL", "C")
        .args(["-hide_banner", "-nostats", "-nostdin", "-n"])
        .args(args)
        .output()
        .expect("install FFmpeg with libvorbis and libmp3lame");
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{args:?}\n{log}");
    log.into_owned()
}

fn final_number(log: &str, key: &str) -> f32 {
    log.lines()
        .rev()
        .find_map(|s| s.trim_start().strip_prefix(key))
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("missing FFmpeg summary field {key}"))
}

#[test]
#[ignore = "requires FFmpeg, run with cargo test --test codecs -- --ignored --nocapture"]
fn separate_decoders_and_ebu_meters_agree() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path();
    // Non-integral seconds and a final packet that is only partially occupied.
    ffmpeg(
        work,
        &[
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.21*sin(2*PI*1076.66*t)|0.18*sin(2*PI*2153.32*t):s=44100:d=3",
            "-af",
            "atrim=end_sample=123457",
            "-c:a",
            "pcm_s24le",
            "master.wav",
        ],
    );
    for (name, codec) in [
        ("master.wav", ""),
        ("pcm.aif", "pcm_s24be"),
        ("pcm.caf", "pcm_s16le"),
        ("audio.flac", "flac"),
        ("audio.ogg", "libvorbis"),
        ("audio.mp3", "libmp3lame"),
        ("alac.m4a", "alac"),
        ("aac.m4a", "aac"),
    ] {
        if !codec.is_empty() {
            let mut args = vec!["-i", "master.wav", "-c:a", codec];
            if name.ends_with(".m4a") {
                // Avoid rounding the edit duration to whole milliseconds.
                args.extend(["-movie_timescale", "44100"]);
            }
            args.push(name);
            ffmpeg(work, &args);
        }
        let clip = media::open(&work.join(name), None, |_| true).unwrap().clip;
        let reading = analysis::inspect(&clip, clip.all(), FftSize::default(), |_| true).unwrap();
        assert_eq!(clip.frames().len(), 123457, "{name}");
        assert_eq!(clip.format().rate(), 44100);
        assert_eq!(clip.format().channels(), 2);
        assert!((reading.peaks[0].hz - 1076.66).abs() < 0.3, "{name}");
        let log = ffmpeg(
            work,
            &[
                "-i",
                name,
                "-filter_complex",
                "ebur128=peak=true:framelog=verbose",
                "-f",
                "null",
                "-",
            ],
        );
        let reference = [final_number(&log, "I:"), final_number(&log, "Peak:")];
        let measured = [
            reading.levels.integrated_lufs.unwrap(),
            reading.levels.true_peak(),
        ];
        eprintln!("{name} [LUFS, dBTP] Sonde {measured:.3?} FFmpeg {reference:?}");
        // FFmpeg's summary rounds to tenths. Independent resamplers and
        // lossy decoders can also disagree by a small amount at a true peak.
        assert!((measured[0] - reference[0]).abs() <= 0.11, "{name}");
        assert!((measured[1] - reference[1]).abs() <= 0.20, "{name}");
    }
}
