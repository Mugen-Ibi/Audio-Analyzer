//! GUI-independent navigation, input provenance and cancellable analysis.

use std::{
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    thread::{self, JoinHandle},
};

use audio_analyzer::{
    Clip, Error, Result, Route,
    analysis::{self, FftSize, Overview, Reading},
    demo::Demo,
    media,
    report::Origin,
};

#[derive(Clone, Debug)]
pub enum Source {
    Demo(Demo),
    File(PathBuf),
    Capture(String),
}

impl Source {
    pub fn name(&self) -> String {
        match self {
            Self::Demo(d) => d.title().into(),
            Self::Capture(name) => name.clone(),
            Self::File(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Demo(_) => "DEMO",
            Self::File(_) => "FILE",
            Self::Capture(_) => "TAKE",
        }
    }
}

pub struct Asset {
    pub clip: Clip,
    pub source: Source,
    pub channels: usize,
    pub route: Route,
    pub overview: Overview,
}

impl Asset {
    pub fn origin(&self) -> Origin {
        Origin {
            route: self.route,
            source_repaired_samples: self.clip.repaired(),
        }
    }
}

#[derive(Clone)]
pub struct Document {
    pub asset: Arc<Asset>,
    pub full: Arc<Reading>,
    pub selected: Option<Arc<Reading>>,
}

impl Document {
    pub fn reading(&self) -> &Arc<Reading> {
        self.selected.as_ref().unwrap_or(&self.full)
    }
}

pub enum Request {
    Demo(Demo),
    File(PathBuf, Option<Route>),
    Take(Clip, Route, String),
    Region(Document, Range<usize>),
}

impl Request {
    pub fn build(self, fft: FftSize, job: &Progress) -> Result<Document> {
        let (clip, source, channels, route) = match self {
            Self::Demo(d) => (d.render(), Source::Demo(d), 2, Route::first(2)?),
            Self::Take(clip, route, name) => {
                let channels = clip.format().channels();
                (clip, Source::Capture(name), channels, route)
            }
            Self::File(path, route) => {
                let decoded = media::open(&path, route, |p| job.update(0.25 * p))?;
                (
                    decoded.clip,
                    Source::File(path),
                    decoded.source_channels,
                    decoded.route,
                )
            }
            Self::Region(mut doc, region) => {
                let clip = &doc.asset.clip;
                let is_full = region == clip.all();
                let replan = fft != doc.full.spectrum.size && is_full;
                if replan {
                    doc.full =
                        Arc::new(analysis::inspect(clip, clip.all(), fft, |p| job.update(p))?);
                }
                doc.selected = if is_full {
                    None
                } else {
                    Some(Arc::new(analysis::inspect(clip, region, fft, |p| {
                        job.update(p)
                    })?))
                };
                return Ok(doc);
            }
        };
        if !job.update(0.25) {
            return Err(Error::Cancelled);
        }
        let overview = Overview::build(clip.frames());
        let full = Arc::new(analysis::inspect(&clip, clip.all(), fft, |p| {
            job.update(0.27 + 0.73 * p)
        })?);
        let asset = Arc::new(Asset {
            clip,
            source,
            channels,
            route,
            overview,
        });
        Ok(Document {
            asset,
            full,
            selected: None,
        })
    }
}

#[derive(Default)]
pub struct Progress {
    cancel: AtomicBool,
    value: AtomicU32,
}

impl Progress {
    pub fn update(&self, fraction: f32) -> bool {
        self.value.store(fraction.to_bits(), Ordering::Relaxed);
        !self.cancel.load(Ordering::Relaxed)
    }
}

/// At most one task of each kind can own an application slot. Cancellation
/// is cooperative and always suppresses delivery, even if the task raced it.
pub struct Task<T> {
    progress: Arc<Progress>,
    handle: Option<JoinHandle<Result<T>>>,
}

impl<T: Send + 'static> Task<T> {
    pub fn spawn(
        name: &str,
        work: impl FnOnce(&Progress) -> Result<T> + Send + 'static,
    ) -> Result<Self> {
        let progress = Arc::<Progress>::default();
        let watch = progress.clone();
        let handle = thread::Builder::new()
            .name(name.to_owned())
            .spawn(move || work(&watch))?;
        Ok(Self {
            progress,
            handle: Some(handle),
        })
    }
    pub fn fraction(&self) -> f32 {
        f32::from_bits(self.progress.value.load(Ordering::Relaxed))
    }
    pub fn cancel(&self) {
        self.progress.cancel.store(true, Ordering::Release);
    }
    pub fn poll(&mut self) -> Option<Result<T>> {
        if !self.handle.as_ref()?.is_finished() {
            return None;
        }
        let result = self.handle.take()?.join().unwrap_or_else(|_| {
            Err(Error::Io(std::io::Error::other(
                "worker stopped unexpectedly",
            )))
        });
        Some(if self.progress.cancel.load(Ordering::Acquire) {
            Err(Error::Cancelled)
        } else {
            result
        })
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Release);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum View {
    #[default]
    Spectrum,
    Spectrogram,
    Stereo,
    Transfer,
    Loudness,
}

impl View {
    pub const ALL: [Self; 5] = [
        Self::Spectrum,
        Self::Spectrogram,
        Self::Stereo,
        Self::Transfer,
        Self::Loudness,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Spectrum => "スペクトラム",
            Self::Spectrogram => "スペクトログラム",
            Self::Stereo => "ステレオ",
            Self::Transfer => "伝達関数",
            Self::Loudness => "ラウドネス",
        }
    }
}

/// A clamped normalized viewport. Frequency is measured in log space and
/// time in linear space. Zoom preserves the point under the mouse cursor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Zoom {
    pub start: f32,
    pub span: f32,
}

impl Default for Zoom {
    fn default() -> Self {
        Self {
            start: 0.,
            span: 1.,
        }
    }
}

impl Zoom {
    pub fn at(self, t: f32) -> f32 {
        self.start + t * self.span
    }
    pub fn unit(self, x: f32) -> f32 {
        (x - self.start) / self.span
    }
    pub fn pan(&mut self, delta: f32) {
        self.start = (self.start + delta * self.span).clamp(0., 1. - self.span);
    }
    pub fn zoom(&mut self, anchor: f32, factor: f32, min: f32) {
        let center = self.at(anchor);
        self.span = (self.span * factor).clamp(min.clamp(0.000001, 1.), 1.);
        self.start = (center - anchor * self.span).clamp(0., 1. - self.span);
    }
}

#[derive(Default)]
pub struct Navigation {
    pub cursor: usize,
    pub time: Zoom,
    pub freq: Zoom,
    pub fixed_hz: Option<f32>,
    pub drag: Option<(usize, usize)>,
}

impl Navigation {
    pub fn reveal(&mut self, range: Range<usize>, total: usize) {
        let n = total.max(1) as f32;
        let min = range.start as f32 / n;
        let max = range.end as f32 / n;
        if min < self.time.start || max > self.time.at(1.) {
            self.time.span = self.time.span.max((max - min) * 1.2).min(1.);
            self.time.start = ((min + max - self.time.span) * 0.5).clamp(0., 1. - self.time.span);
        }
    }

    pub fn fit(&mut self, range: Range<usize>, total: usize) {
        self.time = Zoom::default();
        let total = total.max(1) as f32;
        let min = range.start as f32 / total;
        let max = range.end as f32 / total;
        self.time
            .zoom((min + max) / 2., (max - min) * 1.15, 512. / total);
        self.time.start = ((min + max - self.time.span) * 0.5).clamp(0., 1. - self.time.span);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_anchor_pan_and_fit_are_bounded() {
        let mut z = Zoom::default();
        z.zoom(0.7, 0.5, 0.01);
        assert!((z.at(0.7) - 0.7).abs() < 1e-6);
        z.pan(100.);
        assert_eq!(z.at(1.), 1.);
        z.pan(-100.);
        assert_eq!(z.start, 0.);
        let mut nav = Navigation::default();
        nav.fit(100..200, 10000);
        assert!(nav.time.at(1.) >= 0.02 && nav.time.start <= 0.01);
        nav.reveal(8000..10000, 10000);
        assert_eq!(nav.time.at(1.), 1.);
    }
}
