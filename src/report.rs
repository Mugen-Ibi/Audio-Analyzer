//! Versioned numeric exports. Reports contain no sample stream or path.
//! CSV cells are generated solely from numbers and constant headers.

use std::{
    fs::File,
    io::{BufWriter, Read, Write},
    ops::Range,
    path::Path,
};

use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::{
    Error, Format, Result, Route,
    analysis::{Alignment, FftSize, Finding, Levels, Peak, Reading, Transfer},
};

const SCHEMA: &str = "sonde/1";
// Covers even a 67M-frame, 8 kHz source with a full-scale event every
// 100 ms, additional phase/quiet findings and all 16,385 transfer bins.
const MAX_REFERENCE_BYTES: u64 = 12 * 1024 * 1024;

/// Extra provenance for an offline reading. Input indices become one-based
/// in reports. All frame offsets remain zero-based, half-open.
#[derive(Clone, Copy, Debug)]
pub struct Origin {
    pub route: Route,
    pub source_repaired_samples: usize,
}

#[derive(Serialize)]
pub struct Summary<'a> {
    schema: &'static str,
    version: &'static str,
    rate_hz: u32,
    input_channels: Vec<usize>,
    source_repaired_samples: usize,
    region: Range<usize>,
    duration_s: f64,
    fft_size: usize,
    windows: usize,
    bin_hz: f32,
    levels: &'a Levels,
    peaks: &'a [Peak],
    alignment: Option<Alignment>,
    findings: &'a [Finding],
}

pub fn summary(r: &Reading, origin: Origin) -> Summary<'_> {
    let format = r.spectrum.format;
    let mut channels = vec![origin.route.left() + 1];
    if let Some(other) = origin.route.right() {
        channels.push(other + 1);
    }
    Summary {
        schema: SCHEMA,
        version: env!("CARGO_PKG_VERSION"),
        rate_hz: format.rate(),
        input_channels: channels,
        source_repaired_samples: origin.source_repaired_samples,
        region: r.region.clone(),
        duration_s: format.seconds(r.region.len()),
        fft_size: r.spectrum.size.get(),
        windows: r.spectrum.windows,
        bin_hz: r.spectrum.bin_hz(),
        levels: &r.levels,
        peaks: &r.peaks,
        alignment: r.alignment,
        findings: &r.findings,
    }
}

#[derive(Serialize)]
struct Report<'a> {
    #[serde(flatten)]
    summary: Summary<'a>,
    left_dbfs: Vec<f32>,
    right_dbfs: Option<Vec<f32>>,
    transfer: Option<Vec<Option<Transfer>>>,
}

pub fn json(writer: impl Write, reading: &Reading, origin: Origin) -> Result<()> {
    let bins = &reading.spectrum.bins;
    let stereo = reading.spectrum.format.stereo();
    serde_json::to_writer(
        writer,
        &Report {
            summary: summary(reading, origin),
            left_dbfs: bins.iter().map(|b| b.db[0]).collect(),
            right_dbfs: stereo.then(|| bins.iter().map(|b| b.db[1]).collect()),
            transfer: stereo.then(|| bins.iter().map(|b| b.transfer).collect()),
        },
    )?;
    Ok(())
}

pub fn csv(mut writer: impl Write, reading: &Reading) -> Result<()> {
    writeln!(
        writer,
        "frequency_hz,left_dbfs,right_dbfs,h1_db,phase_deg,coherence"
    )?;
    let spectrum = &reading.spectrum;
    for (i, b) in spectrum.bins.iter().enumerate() {
        write!(
            writer,
            "{:.6},{:.5},",
            i as f64 * f64::from(spectrum.bin_hz()),
            b.db[0]
        )?;
        if spectrum.format.stereo() {
            write!(writer, "{:.5}", b.db[1])?;
        }
        if let Some(t) = b.transfer {
            writeln!(
                writer,
                ",{:.5},{:.5},{:.6}",
                t.gain_db, t.phase_deg, t.coherence
            )?;
        } else {
            writeln!(writer, ",,,")?;
        }
    }
    Ok(())
}

/// First write and flush a same-directory temporary file. Neither failed
/// writes nor name collisions can overwrite the source or an earlier report.
pub fn save_new(path: &Path, write: impl FnOnce(&mut dyn Write) -> Result<()>) -> Result<()> {
    // Fast rejection avoids creating a temporary file for a known collision.
    // Still publish with no-clobber semantics to handle concurrent writers.
    if path.try_exists()? {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "destination already exists",
        )
        .into());
    }
    let folder = path
        .parent()
        .filter(|s| !s.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temp = NamedTempFile::new_in(folder)?;
    let written = (|| -> Result<()> {
        let mut writer = BufWriter::new(temp.as_file_mut());
        write(&mut writer)?;
        writer.flush()?;
        writer.get_ref().sync_all()?;
        Ok(())
    })();
    // On Windows, deleting while a handle is open may leave a temporary
    // directory entry pending. Close the handle before publication or cleanup.
    let temp = temp.into_temp_path();
    written?;
    temp.persist_noclobber(path).map_err(|e| e.error)?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Export {
    Json,
    Csv,
}

impl Export {
    pub fn save(self, path: &Path, reading: &Reading, origin: Origin) -> Result<()> {
        save_new(path, |writer| match self {
            Self::Csv => csv(writer, reading),
            Self::Json => json(writer, reading, origin),
        })
    }
}

/// A comparison is a trace, not audio. Frequencies between the original bin
/// centers are interpolated for display, never extrapolated past Nyquist.
#[derive(Debug, Clone)]
pub struct Reference {
    pub format: Format,
    pub size: FftSize,
    pub db: Vec<[f32; 2]>,
    pub integrated: Option<f32>,
}

impl Reference {
    pub fn from_reading(r: &Reading) -> Self {
        Self {
            format: r.spectrum.format,
            size: r.spectrum.size,
            db: r.spectrum.bins.iter().map(|b| b.db).collect(),
            integrated: r.levels.integrated_lufs,
        }
    }

    pub fn at(&self, hz: f32) -> Option<[f32; 2]> {
        if !hz.is_finite() || hz < 0. || hz > self.format.rate() as f32 * 0.5 {
            return None;
        }
        let bin = hz * self.size.get() as f32 / self.format.rate() as f32;
        let a = self.db.get(bin.floor() as usize)?;
        let b = self.db.get(bin.ceil() as usize)?;
        Some(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * bin.fract()))
    }

    pub fn load(path: &Path) -> Result<Self> {
        #[derive(Deserialize)]
        struct Loudness {
            integrated_lufs: Option<f32>,
        }
        #[derive(Deserialize)]
        struct Saved {
            schema: String,
            rate_hz: u32,
            fft_size: usize,
            left_dbfs: Vec<f32>,
            right_dbfs: Option<Vec<f32>>,
            levels: Loudness,
        }

        let meta = path.metadata()?;
        if !meta.is_file() {
            return Err(Error::Reference("expected a local JSON report".into()));
        }
        if meta.len() > MAX_REFERENCE_BYTES {
            return Err(Error::Reference("report exceeds 12 MiB".into()));
        }
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_REFERENCE_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_REFERENCE_BYTES {
            return Err(Error::Reference("report exceeds 12 MiB".into()));
        }
        let saved: Saved = serde_json::from_slice(&bytes)?;
        if saved.schema != SCHEMA {
            return Err(Error::Reference("unsupported schema".into()));
        }
        let format = Format::new(saved.rate_hz, saved.right_dbfs.is_some())?;
        let size = FftSize::new(saved.fft_size)?;
        let valid = |v: &[f32]| {
            v.len() == size.get() / 2 + 1 && v.iter().all(|d| (-160.0..=130.0).contains(d))
        };
        if !valid(&saved.left_dbfs)
            || saved.right_dbfs.as_ref().is_some_and(|r| !valid(r))
            || saved
                .levels
                .integrated_lufs
                .is_some_and(|v| !(-160.0..=160.0).contains(&v))
        {
            return Err(Error::Reference("invalid magnitude or bin count".into()));
        }
        let db = saved
            .left_dbfs
            .iter()
            .enumerate()
            .map(|(i, &l)| [l, saved.right_dbfs.as_ref().map_or(l, |right| right[i])])
            .collect();
        Ok(Self {
            format,
            size,
            db,
            integrated: saved.levels.integrated_lufs,
        })
    }
}
