//! Headless measurement; no device or display server is required.
#![forbid(unsafe_code)]

use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

use audio_analyzer::{
    Error, Result, Route,
    analysis::{FftSize, inspect},
    demo::Demo,
    media,
    report::{self, Export, Origin},
};
use clap::{Parser, ValueEnum};

#[derive(Clone, Copy, ValueEnum)]
enum Example {
    Nightfall,
    Faults,
    Response,
}

#[derive(Parser)]
#[command(
    version,
    about = "Measure a local audio file, without playing or uploading it.",
    name = "sonde-cli"
)]
struct Args {
    /// WAV, FLAC, AIFF, MP3, Ogg Vorbis, CAF or M4A
    #[arg(required_unless_present = "demo", conflicts_with = "demo")]
    file: Option<PathBuf>,

    /// Inspect a generated signal instead of a file
    #[arg(long, value_enum)]
    demo: Option<Example>,

    /// One channel (3) or reference,measurement (3,4). One-based
    #[arg(long, value_parser = parse_pair, conflicts_with = "demo")]
    channels: Option<Route>,

    /// Region start in seconds, inclusive
    #[arg(long, default_value_t = 0.)]
    from: f64,

    /// Region end in seconds, exclusive
    #[arg(long)]
    to: Option<f64>,

    /// 1024, 2048, 4096, 8192, 16384 or 32768 samples
    #[arg(long, default_value_t = 8192)]
    fft: usize,

    /// Write a new .json report or .csv spectrum; never overwrite
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Include spectrum and transfer bins in stdout JSON
    #[arg(long)]
    full: bool,
}

fn parse_pair(s: &str) -> std::result::Result<Route, String> {
    Route::parse(s, 128).map_err(|_| "choose one or two distinct 1-based channel numbers".into())
}

fn run(args: Args) -> Result<()> {
    let size = FftSize::new(args.fft)?;
    let output = args
        .output
        .map(|path| {
            match path
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .as_deref()
            {
                Some("json") => Ok((path, Export::Json)),
                Some("csv") => Ok((path, Export::Csv)),
                _ => Err(Error::Io(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "use a .json or .csv output path",
                ))),
            }
        })
        .transpose()?;
    let (clip, route) = if let Some(file) = args.file {
        let media = media::open(&file, args.channels, |_| true)?;
        (media.clip, media.route)
    } else {
        let scene = match args.demo.expect("clap requires a file or demo") {
            Example::Nightfall => Demo::Nightfall,
            Example::Faults => Demo::Faults,
            Example::Response => Demo::Response,
        };
        (scene.render(), Route::first(2)?)
    };
    let region = clip.time_range(args.from, args.to)?;
    let origin = Origin {
        route,
        source_repaired_samples: clip.repaired(),
    };
    let reading = inspect(&clip, region, size, |_| true)?;
    if let Some((path, format)) = output {
        format.save(&path, &reading, origin)?;
    }
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    if args.full {
        report::json(&mut stdout, &reading, origin)?;
    } else {
        serde_json::to_writer_pretty(&mut stdout, &report::summary(&reading, origin))?;
    }
    writeln!(stdout)?;
    stdout.flush()?;
    Ok(())
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("sonde-cli: {err}");
            ExitCode::FAILURE
        }
    }
}
