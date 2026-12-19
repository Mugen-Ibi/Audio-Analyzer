use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

fn run(cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_sonde-cli"))
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap()
}

#[test]
fn inspect_a_region_and_write_a_comparable_report() {
    let dir = tempfile::tempdir().unwrap();
    let result = run(
        dir.path(),
        &[
            "--demo",
            "response",
            "--fft",
            "4096",
            "--from",
            "1.001",
            "--to",
            "2.2",
            "-o",
            "測定.JSON",
        ],
    );
    assert!(result.status.success(), "{:?}", result.stderr);
    let stdout: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(stdout["region"], json!({"start":48048,"end":105600}));
    assert_eq!(stdout["fft_size"], 4096);
    assert_eq!(stdout["alignment"]["lag_frames"], 156);
    assert!(stdout.get("left_dbfs").is_none());
    let file = dir.path().join("測定.JSON");
    let contents = fs::read(&file).unwrap();
    let json: Value = serde_json::from_slice(&contents).unwrap();
    assert_eq!(json["left_dbfs"].as_array().unwrap().len(), 2049);
    assert_eq!(json["levels"], stdout["levels"]);
    let second = run(dir.path(), &["--demo", "response", "-o", "測定.JSON"]);
    assert!(!second.status.success());
    assert_eq!(fs::read(file).unwrap(), contents);
}

#[test]
fn full_stdout_csv_and_one_based_channel_selection() {
    let dir = tempfile::tempdir().unwrap();
    let mut wav = hound::WavWriter::create(
        dir.path().join("input.wav"),
        hound::WavSpec {
            channels: 2,
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for _ in 0..48000 {
        wav.write_sample(8192i16).unwrap();
        wav.write_sample(-16384i16).unwrap();
    }
    wav.finalize().unwrap();
    let result = run(
        dir.path(),
        &[
            "input.wav",
            "--channels",
            "2",
            "--fft",
            "1024",
            "--full",
            "--output",
            "levels.csv",
        ],
    );
    assert!(result.status.success());
    let stdout: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(stdout["input_channels"], json!([2]));
    assert_eq!(stdout["levels"]["channels"][0]["dc"], -0.5);
    assert_eq!(stdout["left_dbfs"].as_array().unwrap().len(), 513);
    assert!(stdout["right_dbfs"].is_null());
    assert_eq!(
        fs::read_to_string(dir.path().join("levels.csv"))
            .unwrap()
            .lines()
            .count(),
        514
    );
    for arg in ["0", "1,1", "1,2,3", "1,0", "3", "1;2"] {
        assert!(
            !run(dir.path(), &["input.wav", "--channels", arg])
                .status
                .success()
        );
    }
}

#[test]
fn invalid_parameters_fail_without_writing_output() {
    let dir = tempfile::tempdir().unwrap();
    for args in [
        vec![],
        vec!["bad.wav"],
        vec!["--demo", "response", "bad.wav"],
        vec!["--demo", "response", "-o", "result.wav"],
        vec!["--demo", "response", "--channels", "1,2"],
        vec!["--demo", "response", "--fft", "777"],
        vec!["--demo", "response", "--from", "NaN"],
        vec!["--demo", "response", "--from", "1", "--to", "1"],
        vec!["--demo", "response", "--to", "10.0"],
    ] {
        let result = run(dir.path(), &args);
        assert!(!result.status.success(), "{args:?}");
        assert!(result.stdout.is_empty());
        assert!(!result.stderr.is_empty());
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}
