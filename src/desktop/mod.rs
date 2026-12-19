//! Sonde desktop. The UI owns immutable analysis results and navigation.
//! Slow work is only committed after a complete, successful measurement.

mod chrome;
mod dialogs;
mod inspector;
mod model;
mod plots;
mod session;
mod snapshot;
mod style;
#[cfg(test)]
mod tests;
mod timeline;

use audio_analyzer::{
    Error, Result, Route,
    analysis::{FftSize, Reading},
    demo::Demo,
    device::{Audition, Live},
    report::{self, Reference},
};
use clap::Parser;
use dialogs::{Devices, Dialog};
use eframe::egui::{self, ColorImage, Context, Key, ViewportCommand};
use model::{Document, Navigation, Request, Task, View};
use plots::Chart;
use session::{Session, Stop};
use std::{
    ops::Range,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Parser)]
#[command(version, about = "Sonde audio analyzer")]
struct Args {
    /// Open a local audio file without autoplay.
    file: Option<PathBuf>,
    /// Choose one or two one-based input channels from a file, e.g. 3,4.
    #[arg(long, requires = "file")]
    channels: Option<String>,
    /// Measure from this second in the PNG, inclusive.
    #[arg(long, requires = "snapshot")]
    from: Option<f64>,
    /// Measure up to this second in the PNG, exclusive.
    #[arg(long, requires = "snapshot")]
    to: Option<f64>,
    /// Initial FFT size, a power of two between 1024 and 32768.
    #[arg(long, default_value_t = 8192)]
    fft: usize,
    #[arg(long, value_enum, default_value_t = View::Spectrum)]
    view: View,
    /// Render a new PNG without opening a window or accessing audio devices.
    #[arg(long)]
    snapshot: Option<PathBuf>,
    /// Choose a generated source if no file was supplied.
    #[arg(long, value_parser = ["nightfall", "faults", "response"], conflicts_with = "file")]
    demo: Option<String>,
    #[arg(long, default_value_t = 1260, value_parser = clap::value_parser!(u32).range(780..=4096))]
    width: u32,
    #[arg(long, default_value_t = 820, value_parser = clap::value_parser!(u32).range(560..=2160))]
    height: u32,
}

pub fn run() -> std::result::Result<(), String> {
    let args = Args::parse();
    let scene = match args.demo.as_deref() {
        Some("faults") => Demo::Faults,
        Some("response") => Demo::Response,
        _ => Demo::Nightfall,
    };
    let route = args
        .channels
        .as_deref()
        .map(|s| Route::parse(s, 128))
        .transpose()
        .map_err(|e| e.to_string())?;
    let request = args
        .file
        .map_or(Request::Demo(scene), |p| Request::File(p, route));
    let mut app = Studio::new(args.view);
    app.fft = FftSize::new(args.fft).map_err(|e| e.to_string())?;
    if let Some(path) = args.snapshot {
        if path
            .extension()
            .is_none_or(|e| !e.eq_ignore_ascii_case("png"))
        {
            return Err("snapshot file must have the .png extension".into());
        }
        if path.exists() {
            return Err("snapshot destination already exists".into());
        }
        let progress = model::Progress::default();
        let mut document = request
            .build(app.fft, &progress)
            .map_err(|e| e.to_string())?;
        if args.from.is_some() || args.to.is_some() {
            let range = document
                .asset
                .clip
                .time_range(args.from.unwrap_or_default(), args.to)
                .map_err(|e| e.to_string())?;
            app.nav.cursor = range.start;
            document = Request::Region(document, range)
                .build(app.fft, &progress)
                .map_err(|e| e.to_string())?;
        }
        app.document = Some(document);
        let image = snapshot::render(&mut app, [args.width as usize, args.height as usize])?;
        return png_file(&image, &path).map_err(|e| e.to_string());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Sonde  ·  Audio Analyzer")
            .with_inner_size([args.width as f32, args.height as f32])
            .with_min_inner_size([780., 560.])
            .with_icon(chrome::app_icon())
            .with_drag_and_drop(true),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "Sonde",
        options,
        Box::new(move |cc| {
            style::setup(&cc.egui_ctx);
            app.analyze(request);
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| e.to_string())
}

/// Cheap references for a single render pass. A live view never borrows
/// stale clip metrics while the next hardware snapshot is pending.
#[derive(Clone)]
enum Data {
    File(Document),
    Live(Arc<Live>),
}

impl Data {
    fn reading(&self) -> &Reading {
        match self {
            Self::File(doc) => doc.reading(),
            Self::Live(s) => &s.reading,
        }
    }
    fn live(&self) -> bool {
        matches!(self, Self::Live(_))
    }
    fn stale(&self) -> bool {
        matches!(self,Self::Live(s) if s.updated.elapsed()>Duration::from_millis(700))
    }
    fn selected(&self) -> bool {
        matches!(self,Self::File(d) if d.selected.is_some())
    }
    fn scope(&self, cursor: usize) -> &[audio_analyzer::Frame] {
        match self {
            Self::Live(s) => &s.scope,
            Self::File(doc) => {
                let range = &doc.reading().region;
                let len = range
                    .len()
                    .min(doc.asset.clip.format().rate() as usize / 10);
                let start = cursor
                    .saturating_sub(len / 2)
                    .clamp(range.start, range.end - len);
                &doc.asset.clip.frames()[start..start + len]
            }
        }
    }
}

struct Notice {
    text: String,
    expires: Instant,
    error: bool,
}

struct Baseline {
    name: String,
    trace: Reference,
    visible: bool,
}

struct Studio {
    document: Option<Document>,
    job: Option<Task<Document>>,
    session: Option<Session>,
    devices: Devices,
    audition: Option<Audition>,
    gain: f32,
    last_gain: f32,
    repeat: bool,
    fft: FftSize,
    nav: Navigation,
    view: View,
    chart: Chart,
    baseline: Option<Baseline>,
    dialog: Option<Dialog>,
    editor: dialogs::RegionEditor,
    pending_cursor: Option<usize>,
    check_all: bool,
    notice: Option<Notice>,
    export: Option<Task<String>>,
    close_after_export: bool,
    settled: usize,
    request_png: Option<PathBuf>,
}

impl Studio {
    fn new(view: View) -> Self {
        Self {
            document: None,
            job: None,
            session: None,
            devices: Devices::default(),
            audition: None,
            gain: 0.25,
            last_gain: 0.25,
            repeat: false,
            fft: FftSize::default(),
            nav: Navigation::default(),
            view,
            chart: Chart::default(),
            baseline: None,
            dialog: None,
            editor: Default::default(),
            pending_cursor: None,
            check_all: false,
            notice: None,
            export: None,
            close_after_export: false,
            settled: 0,
            request_png: None,
        }
    }

    fn notify(&mut self, text: impl Into<String>, error: bool) {
        self.notice = Some(Notice {
            text: text.into(),
            error,
            expires: Instant::now() + Duration::from_secs(if error { 10 } else { 4 }),
        });
    }

    fn analyze(&mut self, request: Request) {
        if self.job.is_some() || self.session.is_some() {
            return;
        }
        self.pause();
        self.dialog = None;
        self.notice = None;
        let size = self.fft;
        match Task::spawn("sonde-analysis", move |job| request.build(size, job)) {
            Ok(task) => self.job = Some(task),
            Err(e) => self.finish_analysis(Err(e)),
        }
    }

    fn select(&mut self, region: Range<usize>) {
        if let Some(doc) = &self.document
            && self.session.is_none()
            && !region.is_empty()
        {
            if region == doc.reading().region && self.fft == doc.reading().spectrum.size {
                return;
            }
            self.analyze(Request::Region(doc.clone(), region));
        }
    }

    fn clear_region(&mut self) {
        if let Some(doc) = &self.document {
            self.select(doc.asset.clip.all());
        }
    }

    fn pause(&mut self) {
        if let Some(play) = self.audition.take() {
            play.stop();
        }
    }

    fn toggle_play(&mut self) {
        if self.session.is_some() {
            self.stop_capture(Stop::Analyze);
            return;
        }
        if self.audition.is_some() {
            self.pause();
            return;
        }
        let Some(doc) = &self.document else {
            return;
        };
        let region = doc.reading().region.clone();
        if !region.contains(&self.nav.cursor) {
            self.nav.cursor = region.start;
        }
        match Audition::start(
            doc.asset.clip.clone(),
            region,
            self.nav.cursor,
            self.repeat,
            self.gain,
        ) {
            Ok(a) => self.audition = Some(a),
            Err(e) => self.notify(e.to_string(), true),
        }
    }

    fn seek(&mut self, position: usize) {
        if self.session.is_some() {
            return;
        }
        let Some(doc) = &self.document else {
            return;
        };
        let in_range = doc.reading().region.contains(&position);
        self.nav.cursor = position.min(doc.asset.clip.frames().len() - 1);
        if !in_range {
            self.pause();
            self.clear_region();
        } else if let Some(play) = &self.audition
            && play.seek(position).is_err()
        {
            self.pause();
            self.toggle_play();
        }
    }

    fn finish_analysis(&mut self, result: Result<Document>) {
        let landing = self.pending_cursor.take();
        match result {
            Ok(doc) => {
                let new_source = self
                    .document
                    .as_ref()
                    .is_none_or(|d| !Arc::ptr_eq(&d.asset, &doc.asset));
                if new_source {
                    self.devices.file_route = None;
                    self.nav = Navigation::default();
                    self.chart.reset_source();
                    if doc.asset.clip.repaired() > 0 {
                        self.notify(
                            format!(
                                "不正なサンプル {} 個をゼロに置き換えました",
                                doc.asset.clip.repaired()
                            ),
                            true,
                        );
                    }
                }
                let range = doc.reading().region.clone();
                if doc.selected.is_some() {
                    self.nav
                        .reveal(range.clone(), doc.asset.clip.frames().len());
                }
                if let Some(cursor) = landing.filter(|c| range.contains(c)) {
                    self.nav.cursor = cursor;
                } else if !range.contains(&self.nav.cursor)
                    || self
                        .document
                        .as_ref()
                        .is_some_and(|old| doc.selected.is_some() && old.reading().region != range)
                {
                    self.nav.cursor = range.start;
                }
                self.document = Some(doc);
                self.chart.invalidate();
                self.settled = 0;
            }
            Err(e) => {
                if let Some(d) = &self.document {
                    self.fft = d.reading().spectrum.size;
                }
                if !matches!(e, Error::Cancelled) {
                    self.notify(format!("解析できませんでした　{e}"), true);
                }
            }
        }
    }

    fn poll(&mut self, ctx: &Context) {
        if let Some(result) = self.job.as_mut().and_then(Task::poll) {
            self.job = None;
            self.finish_analysis(result);
        }
        self.poll_capture();
        if let Some(play) = &self.audition {
            self.nav.cursor = play.position();
            if play.is_finished() {
                let play = self.audition.take().unwrap();
                if let Err(e) = play.finish() {
                    self.notify(format!("再生できませんでした　{e}"), true);
                }
            }
        }
        self.poll_export(ctx);
        self.devices.poll(ctx);
        if self.session.is_some()
            || self.audition.is_some()
            || self.job.is_some()
            || self.export.is_some()
        {
            ctx.request_repaint_after(Duration::from_millis(25));
        }
    }

    fn keys(&mut self, ctx: &Context) {
        if self.dialog.is_some() || self.job.is_some() || egui::Popup::is_any_open(ctx) {
            return;
        }
        let pressed = |k| ctx.input(|i| i.key_pressed(k));
        let command = ctx.input(|i| i.modifiers.command);
        if command && pressed(Key::O) {
            self.open_file();
            return;
        }
        if command && pressed(Key::E) {
            self.show_export();
            return;
        }
        if command && pressed(Key::A) {
            self.clear_region();
            return;
        }
        if command {
            return;
        }
        if pressed(Key::F1) {
            self.dialog = Some(Dialog::Help);
        }
        for (key, view) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]
            .into_iter()
            .zip(View::ALL)
        {
            if pressed(key) {
                self.view = view;
            }
        }
        if pressed(Key::Space) && ctx.memory(|m| m.focused().is_none()) {
            self.toggle_play();
        }
        if pressed(Key::Escape) && self.nav.fixed_hz.take().is_none() {
            self.clear_region();
        }
        if pressed(Key::R) {
            self.nav.time = Default::default();
            self.nav.freq = Default::default();
        }
        if pressed(Key::L) {
            self.toggle_repeat();
        }
        if pressed(Key::B) {
            self.toggle_baseline();
        }
        if pressed(Key::T) {
            self.edit_region();
        }
        if let Some(doc) = &self.document
            && self.session.is_none()
        {
            let range = doc.reading().region.clone();
            let step = (doc.asset.clip.format().rate() as usize)
                / if ctx.input(|i| i.modifiers.shift) {
                    100
                } else {
                    10
                };
            if pressed(Key::Home) {
                self.seek(range.start);
            } else if pressed(Key::ArrowLeft) {
                self.seek(self.nav.cursor.saturating_sub(step).max(range.start));
            } else if pressed(Key::ArrowRight) {
                self.seek((self.nav.cursor + step).min(range.end - 1));
            }
        }
    }

    fn toggle_repeat(&mut self) {
        self.repeat = !self.repeat;
        if let Some(play) = &self.audition {
            play.set_repeat(self.repeat);
        }
    }

    fn data(&self) -> Option<Data> {
        if let Some(s) = &self.session {
            s.latest.clone().map(Data::Live)
        } else {
            self.document.clone().map(Data::File)
        }
    }

    fn toggle_baseline(&mut self) {
        if let Some(base) = &mut self.baseline {
            base.visible = !base.visible;
        } else {
            self.pin_baseline();
        }
    }

    fn pin_baseline(&mut self) {
        let Some(data) = self.data() else {
            return;
        };
        if data.stale() || data.reading().spectrum.windows == 0 {
            return;
        }
        let name = match &data {
            Data::File(doc) => doc.asset.source.name(),
            Data::Live(_) => "Live".into(),
        };
        self.chart.forget_reference();
        self.baseline = Some(Baseline {
            name,
            trace: Reference::from_reading(data.reading()),
            visible: true,
        });
        self.view = View::Spectrum;
        self.notify(
            "比較基準を固定しました。別の区間やファイルを選んでも保持します",
            false,
        );
    }
}

impl Studio {
    fn render(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.keys(&ctx);
        self.drop_files(&ctx);
        let data = self.data();
        ui.add_enabled_ui(self.job.is_none(), |ui| self.workspace(ui, data.as_ref()));
        self.dialogs(&ctx);
        self.finish_frame(&ctx);
    }
}

impl eframe::App for Studio {
    fn raw_input_hook(&mut self, _: &Context, input: &mut egui::RawInput) {
        // During the two settling frames a dropped file or a queued shortcut
        // must not change the source or open another dialog in the PNG.
        // Keep releases so no keys or buttons remain held after the capture.
        if self.request_png.is_some() {
            use egui::Event;
            input.dropped_files.clear();
            input.hovered_files.clear();
            input.events.retain(|event| {
                matches!(
                    event,
                    Event::Key { pressed: false, .. }
                        | Event::PointerButton { pressed: false, .. }
                        | Event::WindowFocused(_)
                )
            });
            input.events.push(Event::PointerGone);
        }
    }

    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.poll(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.render(ui);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if let Some(play) = self.audition.take() {
            let _ = play.finish();
        }
        if let Some(session) = self.session.take() {
            session.close();
        }
    }
}

fn png_file(image: &ColorImage, path: &std::path::Path) -> Result<()> {
    report::save_new(path, |writer| {
        let mut encoder = png::Encoder::new(writer, image.width() as u32, image.height() as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut png = encoder.write_header().map_err(std::io::Error::other)?;
        png.write_image_data(image.as_raw())
            .map_err(std::io::Error::other)?;
        png.finish().map_err(std::io::Error::other)?;
        Ok(())
    })
}

impl Studio {
    fn poll_export(&mut self, ctx: &Context) {
        // Keep painting while the capture is pending, even if the user
        // immediately minimizes the window. Never block the UI on file I/O.
        if self.request_png.is_some() {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        }
        if (self.request_png.is_some() || self.export.is_some())
            && ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.close_after_export = true;
        }
        if let Some(result) = self.export.as_mut().and_then(Task::poll) {
            self.export = None;
            let close = std::mem::take(&mut self.close_after_export);
            match result {
                Ok(name) => {
                    self.notify(format!("{name} を保存しました"), false);
                    if close {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                    }
                }
                Err(e) => self.notify(format!("保存できませんでした　{e}"), true),
            }
        }
    }

    fn finish_frame(&mut self, ctx: &Context) {
        if self.request_png.is_some() && self.dialog.is_none() && self.job.is_none() {
            self.settled += 1;
            if self.settled < 3 {
                ctx.request_repaint();
                return;
            }
            if let Some(path) = self.request_png.take() {
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                match Task::spawn("sonde-image", move |_| {
                    let image: Arc<ColorImage> =
                        rx.recv_timeout(Duration::from_secs(8)).map_err(|_| {
                            Error::Io(std::io::Error::other("画面を取得できませんでした"))
                        })?;
                    png_file(&image, &path)?;
                    Ok(path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned())
                }) {
                    Ok(task) => {
                        self.export = Some(task);
                        ctx.send_viewport_cmd(ViewportCommand::Screenshot(
                            egui::ScreenshotCallback::new(move |image| {
                                let _ = tx.try_send(image);
                            }),
                        ));
                    }
                    Err(e) => {
                        self.close_after_export = false;
                        self.notify(e.to_string(), true);
                    }
                }
            }
        }
    }
}
