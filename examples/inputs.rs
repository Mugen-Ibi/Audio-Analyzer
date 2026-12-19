//! List sources or smoke-test one explicit input; never save or play audio.
use audio_analyzer::{
    Error, Result, Route,
    analysis::FftSize,
    device::{self, Capture},
};
use std::{
    env, thread,
    time::{Duration, Instant},
};

fn main() -> Result<()> {
    let inputs = device::list()?;
    let mut args = env::args().skip(1);
    let Some(index) = args.next() else {
        for (i, device) in inputs.iter().enumerate() {
            println!(
                "{i:>2}  {:8} {} {}",
                device.backend.label(),
                if device.default { "*" } else { " " },
                device.name
            );
        }
        return Ok(());
    };
    let device = inputs
        .get(index.parse::<usize>().map_err(|_| Error::Range)?)
        .ok_or(Error::Range)?
        .clone();
    let d = device.clone();
    let spec = thread::spawn(move || d.probe())
        .join()
        .expect("probe worker")?;
    println!(
        "{} {}: {} Hz, {} channels, {:?} buffer",
        device.backend.label(),
        device.name,
        spec.rate,
        spec.channels.len(),
        spec.buffer
    );
    println!("{}", spec.channels.join(" | "));
    let Some(seconds) = args.next() else {
        return Ok(());
    };
    let seconds = seconds.parse::<u64>().map_err(|_| Error::Range)?;
    let route = match args.next() {
        Some(pair) => Route::parse(&pair, spec.channels.len())?,
        None => Route::first(spec.channels.len())?,
    };
    if seconds == 0 || args.next().is_some() {
        return Err(Error::Range);
    }
    let session = Capture::start(device, route, FftSize::default())?;
    let start = Instant::now();
    let mut snapshots = 0;
    let mut last = 0;
    while start.elapsed() < Duration::from_secs(seconds) && !session.is_finished() {
        thread::sleep(Duration::from_millis(20));
        if let Some(s) = session.take_latest() {
            snapshots += 1;
            last = s.reading.region.end;
        }
    }
    let result = session.finish()?;
    println!(
        "{snapshots} snapshots, last at {last} frames, retained {:.3} s, {} dropped frames, {} interruptions, {} repaired samples",
        result.clip.duration(),
        result.lost_frames,
        result.interruptions,
        result.clip.repaired()
    );
    if let Some(warning) = result.warning {
        return Err(Error::Device(warning));
    }
    if last == 0 {
        return Err(Error::Empty);
    }
    Ok(())
}
