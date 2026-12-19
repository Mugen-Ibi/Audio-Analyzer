//! Fixtures are written by a different Rust WAV implementation. No external
//! tool, repository audio, live microphone or network is used in these tests.
use audio_analyzer::{Error, Route, media};
use hound::{SampleFormat, WavSpec, WavWriter};
use std::fs;

#[test]
fn routable_multichannel_pcm_is_not_downmixed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("テスト 4ch 音源.wav");
    let mut wav = WavWriter::create(
        &path,
        WavSpec {
            channels: 4,
            sample_rate: 96000,
            bits_per_sample: 24,
            sample_format: SampleFormat::Int,
        },
    )
    .unwrap();
    for i in 0..5023 {
        for sample in [0, 1 << 22, -(1 << 22), i << 8] {
            wav.write_sample(sample).unwrap();
        }
    }
    wav.finalize().unwrap();
    let mut times = vec![];
    let decoded = media::open(&path, Some(Route::new(3, Some(2), 4).unwrap()), |p| {
        times.push(p);
        true
    })
    .unwrap();
    assert_eq!(decoded.source_channels, 4);
    assert_eq!(decoded.route.left(), 3);
    assert_eq!(decoded.clip.format().rate(), 96000);
    assert_eq!(decoded.clip.frames().len(), 5023);
    assert_eq!(decoded.clip.frames()[5022], [5022. / 32768., -0.5]);
    assert!(times.windows(2).all(|w| w[1] >= w[0]));
    assert_eq!(times.first(), Some(&0.));
    assert_eq!(times.last(), Some(&1.));
    let mono = media::open(&path, Some(Route::new(1, None, 4).unwrap()), |_| true).unwrap();
    assert_eq!(mono.clip.format().channels(), 1);
    assert!(mono.clip.frames().iter().all(|s| *s == [0.5; 2]));
    let error = media::open(&path, Some(Route::new(4, None, 5).unwrap()), |_| true).unwrap_err();
    assert!(matches!(error, Error::Channels(4)));
}

#[test]
fn decoding_ignores_extension_and_repairs_only_invalid_floats() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mono.data");
    let mut wav = WavWriter::create(
        &path,
        WavSpec {
            channels: 1,
            sample_rate: 32000,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        },
    )
    .unwrap();
    for x in [0.2, 1.12, -1.1, f32::NAN, f32::INFINITY, -1e25, 0.75] {
        wav.write_sample(x).unwrap();
    }
    wav.finalize().unwrap();
    let decoded = media::open(&path, None, |_| true).unwrap();
    assert_eq!(decoded.clip.repaired(), 3);
    assert_eq!(
        decoded.clip.frames(),
        &[
            [0.2; 2], [1.12; 2], [-1.1; 2], [0.; 2], [0.; 2], [0.; 2], [0.75; 2]
        ]
    );
    assert_eq!(decoded.source_channels, 1);
    assert_eq!(decoded.route.right(), None);
}

#[test]
fn partial_wav_is_not_a_complete_measurement() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("short.wav");
    let mut wav = WavWriter::create(
        &path,
        WavSpec {
            channels: 2,
            sample_rate: 44100,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        },
    )
    .unwrap();
    for x in 0..20_000i16 {
        wav.write_sample(x).unwrap();
    }
    wav.finalize().unwrap();
    let good = fs::read(&path).unwrap();
    for len in [0, 1, 9, 23, 44, 45, 3000, 10000, good.len() - 1] {
        fs::write(&path, &good[..len]).unwrap();
        let result = media::open(&path, None, |_| true);
        assert!(
            result.is_err(),
            "truncated document accepted at {len} bytes"
        );
    }
}

#[test]
fn directories_garbage_impossible_rates_and_cancellation_fail_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    assert!(media::open(dir.path(), None, |_| true).is_err());
    let path = dir.path().join("bad.wav");
    fs::write(&path, b"This is not a media file.").unwrap();
    assert!(media::open(&path, None, |_| true).is_err());
    for hz in [4000, 48000, 500000] {
        let mut wav = WavWriter::create(
            &path,
            WavSpec {
                channels: 1,
                sample_rate: hz,
                bits_per_sample: 16,
                sample_format: SampleFormat::Int,
            },
        )
        .unwrap();
        for i in 0..20000_i16 {
            wav.write_sample(i).unwrap();
        }
        wav.finalize().unwrap();
        if hz == 48000 {
            let mut packets = 0;
            assert!(matches!(
                media::open(&path, None, |_| {
                    packets += 1;
                    packets < 3
                }),
                Err(Error::Cancelled)
            ));
            assert_eq!(packets, 3);
        } else {
            assert!(matches!(
                media::open(&path, None, |_| true),
                Err(Error::Rate(_))
            ));
        }
    }
}
