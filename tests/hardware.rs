#![cfg(feature = "devices")]

use audio_analyzer::{
    Clip, Format, Route,
    analysis::{self, FftSize},
    device::{self, Audition, Capture},
};
use std::{
    env, thread,
    time::{Duration, Instant},
};

#[test]
#[ignore = "requires an explicit SONDE_INPUT device index; keeps audio in RAM only"]
fn open_receive_review_and_reconnect() {
    let index: usize = env::var("SONDE_INPUT")
        .expect("see cargo run --example inputs")
        .parse()
        .unwrap();
    let device = device::list().unwrap()[index].clone();
    for mono in [false, true, false] {
        let d = device.clone();
        let spec = thread::spawn(move || d.probe()).join().unwrap().unwrap();
        let channels = spec.channels.len();
        let pair = match env::var("SONDE_CHANNELS") {
            Ok(v) => Route::parse(&v, channels).unwrap(),
            Err(_) => Route::first(channels).unwrap(),
        };
        let route = if mono {
            Route::new(pair.left(), None, channels).unwrap()
        } else {
            pair
        };
        let size = FftSize::new(4096).unwrap();
        let capture = Capture::start(device.clone(), route, size).unwrap();
        let now = Instant::now();
        let mut snapshots = 0;
        while now.elapsed() < Duration::from_secs(2) && !capture.is_finished() {
            if let Some(snapshot) = capture.take_latest() {
                assert_eq!(snapshot.route, route);
                assert_eq!(snapshot.reading.spectrum.format.rate(), spec.rate);
                snapshots += 1;
            }
            thread::sleep(Duration::from_millis(15));
        }
        capture.request_stop();
        let result = capture.finish().unwrap();
        assert!(result.warning.is_none(), "{:?}", result.warning);
        assert!(snapshots >= 8);
        assert!(result.clip.duration() > 1.);
        assert_eq!(result.lost_frames, 0);
        assert_eq!(result.interruptions, 0);
        let reading = analysis::inspect(&result.clip, result.clip.all(), size, |_| true).unwrap();
        assert!(reading.spectrum.windows > 0);
        assert_eq!(
            reading.levels.channels.len(),
            1 + usize::from(route.right().is_some())
        );
        eprintln!(
            "{} {} Hz, {} channels: {snapshots} snapshots, {:.2}s captured and reanalyzed",
            device.backend.label(),
            spec.rate,
            reading.levels.channels.len(),
            result.clip.duration()
        );
    }
}

#[test]
#[ignore = "opens the default output, rendering zeros only"]
fn silent_preview_and_stop() {
    let clip = Clip::new(Format::new(44_100, true).unwrap(), vec![[0.; 2]; 44100]).unwrap();
    for looping in [false, true] {
        let play = Audition::start(clip.clone(), 200..22050, 300, looping, 0.).unwrap();
        let now = Instant::now();
        while !play.is_finished() && now.elapsed() < Duration::from_secs(1) {
            thread::sleep(Duration::from_millis(20));
        }
        let position = play.position();
        let finished = play.is_finished();
        play.finish().unwrap();
        assert!(position > 300 && position <= 22050);
        assert_eq!(finished, !looping);
    }
}
