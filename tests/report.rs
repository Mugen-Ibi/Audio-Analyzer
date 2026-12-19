use audio_analyzer::{
    Clip, Error, Format, Route,
    analysis::{self, FftSize, Reading},
    report::{self, Export, Origin, Reference},
};
use serde_json::{Value, json};
use std::fs;
use std::io::{self, Write};

fn fixture(stereo: bool, fft: usize) -> (Reading, Origin) {
    let f = Format::new(44100, stereo).unwrap();
    let mut seed = 0x98403u32;
    let frames = (0..110250)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let x = (seed as i32 as f32) * 2f32.powi(-32);
            [x, 0.5 * x]
        })
        .collect();
    let clip = Clip::new(f, frames).unwrap();
    let reading =
        analysis::inspect(&clip, 441..110250, FftSize::new(fft).unwrap(), |_| true).unwrap();
    let origin = Origin {
        route: Route::new(3, stereo.then_some(0), 4).unwrap(),
        source_repaired_samples: clip.repaired(),
    };
    (reading, origin)
}

#[test]
fn full_report_round_trips_and_omits_private_source_details() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("非公開の測定ファイル.json");
    let (reading, origin) = fixture(true, 32768);
    Export::Json.save(&path, &reading, origin).unwrap();
    let bytes = fs::read_to_string(&path).unwrap();
    assert!(!bytes.contains("非公開"));
    assert!(!bytes.contains("path"));
    let document: Value = serde_json::from_str(&bytes).unwrap();
    assert_eq!(document["schema"], "sonde/1");
    assert_eq!(document["region"], json!({"start":441,"end":110250}));
    assert_eq!(document["input_channels"], json!([4, 1]));
    assert_eq!(document["left_dbfs"].as_array().unwrap().len(), 16385);
    assert_eq!(document["transfer"].as_array().unwrap().len(), 16385);
    let baseline = Reference::load(&path).unwrap();
    let direct = Reference::from_reading(&reading);
    assert_eq!(baseline.format, direct.format);
    assert_eq!(baseline.db, direct.db);
    assert_eq!(baseline.integrated, direct.integrated);
    assert_eq!(baseline.at(22050.), Some(*baseline.db.last().unwrap()));
    assert_eq!(baseline.at(22051.), None);
    assert_eq!(baseline.at(f32::NAN), None);
    assert_eq!(baseline.at(-0.1), None);
    let midpoint = baseline.at(reading.spectrum.bin_hz() * 0.5).unwrap()[0];
    assert!((midpoint - (direct.db[0][0] + direct.db[1][0]) * 0.5).abs() < 0.0001);
}

#[test]
fn mono_reports_contain_no_right_or_transfer_values() {
    let dir = tempfile::tempdir().unwrap();
    let (reading, origin) = fixture(false, 1024);
    let path = dir.path().join("mono.json");
    Export::Json.save(&path, &reading, origin).unwrap();
    let data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(data["input_channels"], json!([4]));
    assert!(data["transfer"].is_null() && data["right_dbfs"].is_null());
    assert_eq!(data["levels"]["channels"].as_array().unwrap().len(), 1);
    let loaded = Reference::load(&path).unwrap();
    assert!(!loaded.format.stereo());
    assert_eq!(loaded.db[5][0], loaded.db[5][1]);
    let mut csv = vec![];
    report::csv(&mut csv, &reading).unwrap();
    let text = String::from_utf8(csv).unwrap();
    assert_eq!(text.lines().count(), 514);
    assert!(
        text.lines()
            .skip(1)
            .all(|line| line.split(',').count() == 6 && line.ends_with(",,,,"))
    );
}

#[test]
fn csv_carries_real_transfer_bins_and_exact_endpoints() {
    let (reading, _) = fixture(true, 2048);
    let mut out = vec![];
    report::csv(&mut out, &reading).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.lines().count(), 1026);
    assert!(text.lines().nth(1).unwrap().starts_with("0.000000,"));
    assert!(text.lines().last().unwrap().starts_with("22050.000000,"));
    for line in text.lines().skip(1) {
        let v: Vec<_> = line.split(',').map(|n| n.parse::<f64>().unwrap()).collect();
        assert_eq!(v.len(), 6);
        assert!(v.iter().all(|f| f.is_finite()));
        assert!((v[3] + 6.0206).abs() < 0.0001 && v[4].abs() < 0.0001 && v[5] == 1.);
    }
}

#[test]
fn failed_writes_collisions_and_races_do_not_damage_an_existing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("safe.json");
    let error = report::save_new(&path, |w| {
        w.write_all(b"partial")?;
        Err(Error::Io(io::Error::other("simulated error")))
    });
    assert!(error.is_err());
    assert!(!path.exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    let barrier = std::sync::Barrier::new(5);
    std::thread::scope(|scope| {
        let run = |i: u8| {
            barrier.wait();
            report::save_new(&path, |w| {
                w.write_all(&[i; 65536])?;
                Ok(())
            })
        };
        let jobs: Vec<_> = (1..=5).map(|i| scope.spawn(move || run(i))).collect();
        let won = jobs
            .into_iter()
            .map(|j| j.join().unwrap())
            .filter(Result::is_ok)
            .count();
        assert_eq!(won, 1);
    });
    let winner = fs::read(&path).unwrap();
    assert_eq!(winner, vec![winner[0]; 65536]);
    assert!(report::save_new(&path, |_| Ok(())).is_err());
    assert_eq!(fs::read(&path).unwrap(), winner);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn references_reject_unknown_schema_malformed_arrays_and_bad_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("report.json");
    let valid = json!({"schema":"sonde/1","rate_hz":48000,"fft_size":1024,"levels":{"integrated_lufs":null},"left_dbfs":vec![-80.0;513]});
    for (key, value) in [
        ("schema", json!("other/1")),
        ("rate_hz", json!(0)),
        ("fft_size", json!(1)),
        ("left_dbfs", json!([1.])),
        ("right_dbfs", json!(vec![0.; 514])),
        ("left_dbfs", json!(vec![-170.; 513])),
        ("levels", json!({"integrated_lufs":1e50})),
    ] {
        let mut changed = valid.clone();
        changed[key] = value;
        fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
        assert!(Reference::load(&path).is_err(), "{key} was accepted");
    }
    let mut file = fs::File::create(&path).unwrap();
    file.write_all(b"{}").unwrap();
    file.set_len(16 * 1024 * 1024).unwrap();
    drop(file);
    assert!(matches!(Reference::load(&path), Err(Error::Reference(_))));
}
