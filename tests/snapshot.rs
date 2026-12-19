#![cfg(feature = "desktop")]

use std::{fs, io::Cursor, path::Path, process::Command};

fn snapshot(dir: &Path, name: &str, options: &[&str]) -> bool {
    Command::new(env!("CARGO_BIN_EXE_sonde"))
        .current_dir(dir)
        .args(["--snapshot", name])
        .args(options)
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn headless_measurement_is_a_nonempty_png_and_never_replaces_a_file() {
    let work = tempfile::tempdir().unwrap();
    let dir = work.path();
    let name = "計測.png";
    let args = [
        "--demo", "response", "--view", "transfer", "--width", "780", "--height", "560", "--from",
        "1.25", "--to", "2.5", "--fft", "4096",
    ];
    assert!(snapshot(dir, name, &args));
    let bytes = fs::read(dir.join(name)).unwrap();
    let mut reader = png::Decoder::new(Cursor::new(&bytes)).read_info().unwrap();
    let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut pixels).unwrap();
    assert_eq!(
        (info.width, info.height, info.color_type),
        (780, 560, png::ColorType::Rgba)
    );
    // Accent, text and background pixels must all be present.
    for rgb in [[87, 230, 191], [238, 243, 250], [22, 26, 33]] {
        assert!(
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|rgba| rgba[..3] == rgb)
                .count()
                > 100
        );
    }
    assert!(pixels.as_chunks::<4>().0.iter().all(|rgba| rgba[3] == 255));
    assert!(!snapshot(dir, name, &args));
    assert_eq!(fs::read(dir.join(name)).unwrap(), bytes);
    for invalid in [
        &["missing.wav"][..],
        &["--width", "779"],
        &["--height", "2161"],
        &["--fft", "8193"],
        &["--demo", "response", "--from", "3", "--to", "1"],
        &["--channels", "1,2"],
    ] {
        assert!(!snapshot(dir, "failed.png", invalid));
        assert!(!dir.join("failed.png").exists());
    }
    assert!(!snapshot(dir, "invalid.wav", &args));
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}
