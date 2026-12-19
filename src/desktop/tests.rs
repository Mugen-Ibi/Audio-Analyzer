//! In-process UI checks. No window system, audio hardware or system
//! interaction is needed: these drive the real egui layout and model.
use super::*;
use audio_analyzer::{Clip, Format};
use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};

struct Harness {
    app: Studio,
    ctx: Context,
    screen: Rect,
    labels: Vec<(String, Rect)>,
}

impl Harness {
    fn new(stereo: bool) -> Self {
        let ctx = Context::default();
        style::setup(&ctx);
        let mut app = Studio::new(View::Spectrum);
        let rate = 8000;
        let frames = (0..rate * 4)
            .map(|i| {
                let a = if i == 13000 {
                    1.125
                } else if (4000..10000).contains(&i) {
                    0.
                } else {
                    0.28 * (i as f32 * 0.34).cos()
                };
                [a, if i > 18000 { -a } else { a }]
            })
            .collect();
        let clip = Clip::new(Format::new(rate, stereo).unwrap(), frames).unwrap();
        app.fft = FftSize::new(1024).unwrap();
        let route = Route::first(clip.format().channels()).unwrap();
        let doc = Request::Take(clip, route, "測定".into())
            .build(app.fft, &model::Progress::default())
            .unwrap();
        app.document = Some(doc);
        let mut test = Self {
            app,
            ctx,
            labels: Vec::new(),
            screen: Rect::from_min_size(Pos2::ZERO, vec2(1260., 820.)),
        };
        test.paint(Vec::new());
        test.paint(Vec::new());
        test
    }

    fn frame(&mut self, mut input: RawInput) {
        input.screen_rect = Some(self.screen);
        let mut out = self.ctx.run_ui(input, |ui| {
            self.app.poll(ui.ctx());
            self.app.render(ui);
        });
        out.textures_delta.clear();
        assert!(!out.shapes.is_empty());
        self.labels.clear();
        for s in &out.shapes {
            if let egui::Shape::Text(t) = &s.shape {
                let r = t.visual_bounding_rect();
                if s.clip_rect.contains(r.center()) {
                    self.labels.push((t.galley.text().to_owned(), r));
                }
            }
        }
        let primitives = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        for primitive in primitives {
            if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                assert!(mesh.is_valid());
                assert!(mesh.vertices.iter().all(|vertex| vertex.pos.is_finite()));
            }
        }
    }
    fn paint(&mut self, events: Vec<Event>) {
        self.frame(RawInput {
            events,
            ..Default::default()
        });
    }
    fn settle(&mut self) {
        let until = Instant::now() + Duration::from_secs(15);
        while self.app.job.is_some() || self.app.export.is_some() {
            assert!(Instant::now() < until, "worker did not complete");
            std::thread::sleep(Duration::from_millis(1));
            self.app.poll(&self.ctx);
        }
        self.paint(vec![]);
        self.paint(vec![]);
    }
    fn press(&mut self, key: Key) {
        for pressed in [true, false] {
            self.paint(vec![Event::Key {
                key,
                physical_key: Some(key),
                pressed,
                repeat: false,
                modifiers: Modifiers::default(),
            }]);
        }
    }

    fn point(&mut self, x: f32, y: f32, pressed: bool) {
        let pos = pos2(x, y);
        self.paint(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::default(),
            },
        ]);
    }
    fn click(&mut self, x: f32, y: f32) {
        self.point(x, y, true);
        self.point(x, y, false);
        self.paint(vec![]);
    }
    fn click_label(&mut self, name: &str) {
        let r = self
            .labels
            .iter()
            .rev()
            .find(|(s, _)| s == name)
            .unwrap_or_else(|| panic!("missing {name} {:?}", self.labels))
            .1;
        self.click(r.center().x, r.center().y);
    }
    fn dialog_bounds(&self, d: Dialog) -> Rect {
        self.ctx
            .memory(|m| m.area_rect(egui::Id::unique(("options", d))))
            .unwrap()
    }
}

#[test]
fn views_and_modals_fit_and_render_at_minimum_and_wide_sizes() {
    for stereo in [false, true] {
        let mut h = Harness::new(stereo);
        for (w, height) in [(780., 560.), (1040., 675.), (1630., 990.)] {
            h.screen = Rect::from_min_size(Pos2::ZERO, vec2(w, height));
            for (key, view) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5]
                .into_iter()
                .zip(View::ALL)
            {
                h.press(key);
                assert_eq!(h.app.view, view);
                h.paint(vec![Event::PointerMoved(pos2(0.35 * w, 0.45 * height))]);
            }
            for dialog in [
                Dialog::Region,
                Dialog::Help,
                Dialog::Source,
                Dialog::Settings,
                Dialog::Export,
                Dialog::Findings,
                Dialog::Baseline,
                Dialog::Inputs,
            ] {
                h.app.dialog = Some(dialog);
                for _ in 0..4 {
                    h.paint(vec![]);
                }
                let area = h.dialog_bounds(dialog);
                assert!(
                    h.screen.expand(0.5).contains_rect(area),
                    "{dialog:?} {area:?} outside {:?}",
                    h.screen
                );
                h.press(Key::Escape);
                assert_eq!(h.app.dialog, None);
            }
        }
    }
}

#[test]
fn pointer_selection_fixed_cursor_and_reference_survive_view_changes() {
    let mut h = Harness::new(true);
    h.point(326., 732., true);
    h.paint(vec![Event::PointerMoved(pos2(486., 732.))]);
    h.point(630., 732., false);
    h.settle();
    let region = h.app.document.as_ref().unwrap().reading().region.clone();
    assert_eq!(region, 8000..16000);
    assert_eq!(h.app.nav.cursor, 8000);
    assert!(h.app.data().unwrap().selected());
    h.press(Key::B);
    assert!(h.app.baseline.as_ref().unwrap().visible);
    h.click(530., 320.);
    let frequency = h.app.nav.fixed_hz.unwrap();
    h.press(Key::Num4);
    assert_eq!(h.app.view, View::Transfer);
    assert_eq!(h.app.nav.fixed_hz, Some(frequency));
    h.press(Key::Escape);
    assert!(h.app.nav.fixed_hz.is_none());
    assert!(h.app.data().unwrap().selected());
    h.press(Key::Escape);
    h.settle();
    assert!(!h.app.data().unwrap().selected());
    assert!(h.app.baseline.as_ref().unwrap().visible);
    h.press(Key::B);
    assert!(!h.app.baseline.as_ref().unwrap().visible);
    h.press(Key::L);
    assert!(h.app.repeat);
    h.press(Key::ArrowRight);
    assert_eq!(h.app.nav.cursor, 8800);
    h.press(Key::Home);
    assert_eq!(h.app.nav.cursor, 0);
}

#[test]
fn failed_and_cancelled_loads_keep_the_previous_measurement() {
    let mut h = Harness::new(false);
    let original = h.app.document.as_ref().unwrap().asset.clone();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unreadable.wav");
    std::fs::write(&path, b"Not audio").unwrap();
    h.app.analyze(Request::File(path, None));
    h.settle();
    assert!(h.app.notice.as_ref().unwrap().error);
    assert!(Arc::ptr_eq(
        &h.app.document.as_ref().unwrap().asset,
        &original
    ));

    h.app.fft = FftSize::new(4096).unwrap();
    h.app.select(2000..8000);
    h.app.job.as_ref().unwrap().cancel();
    h.settle();
    assert_eq!(h.app.fft.get(), 1024);
    assert!(h.app.notice.is_none());
    assert!(Arc::ptr_eq(
        &h.app.document.as_ref().unwrap().asset,
        &original
    ));
    assert!(h.app.document.as_ref().unwrap().selected.is_none());
}

#[test]
fn changing_fft_during_a_selection_and_returning_to_full_keeps_the_new_size() {
    let mut h = Harness::new(true);
    h.app.select(50..25000);
    h.settle();
    h.app.fft = FftSize::new(2048).unwrap();
    h.app.select(50..25000);
    h.settle();
    assert_eq!(h.app.data().unwrap().reading().spectrum.size, h.app.fft);
    h.app.clear_region();
    h.settle();
    let doc = h.app.document.as_ref().unwrap();
    assert!(doc.selected.is_none());
    assert_eq!(doc.full.spectrum.size.get(), 2048);
}

#[test]
fn png_saving_is_lossless_and_respects_collisions() {
    let path = tempfile::tempdir().unwrap();
    let file = path.path().join("測定.png");
    let pixels = ColorImage::filled([16, 9], style::MINT);
    png_file(&pixels, &file).unwrap();
    assert!(png_file(&pixels, &file).is_err());
    let bytes = std::fs::read(&file).unwrap();
    let mut reader = png::Decoder::new(std::io::Cursor::new(bytes))
        .read_info()
        .unwrap();
    let mut buffer = vec![0; reader.output_buffer_size().unwrap()];
    let result = reader.next_frame(&mut buffer).unwrap();
    assert_eq!((result.width, result.height), (16, 9));
    assert_eq!(&buffer[..result.buffer_size()], pixels.as_raw());
}

#[test]
fn actual_finding_rows_seek_to_the_problem_and_allow_another_jump() {
    let mut h = Harness::new(true);
    assert_eq!(h.app.document.as_ref().unwrap().full.findings.len(), 3);
    h.click_label("検出箇所　3 件");
    h.settle();
    assert_eq!(h.app.dialog, Some(Dialog::Findings));
    h.click_label("フルスケール");
    h.settle();
    assert_eq!(h.app.view, View::Stereo);
    assert_eq!(h.app.nav.cursor, 13000);
    assert_eq!(h.app.data().unwrap().reading().region, 11_400..14_601);
    h.click_label("検出箇所　1 件");
    h.settle();
    h.click_label("音源全体　3 件");
    h.settle();
    h.click_label("無音に近い区間");
    h.settle();
    assert_eq!(h.app.nav.cursor, 4000);
    assert_eq!(h.app.view, View::Loudness);
}

#[test]
fn settings_and_source_buttons_do_not_leak_events_to_the_workspace() {
    let mut h = Harness::new(true);
    h.click_label("FFT 1024");
    h.settle();
    assert_eq!(h.app.dialog, Some(Dialog::Settings));
    h.click_label("1/3 oct");
    h.click_label("2048");
    h.settle();
    assert_eq!(h.app.chart.smooth, 3);
    assert_eq!(h.app.data().unwrap().reading().spectrum.size.get(), 2048);
    assert_eq!(h.app.nav.fixed_hz, None);
    h.click_label("測定");
    h.settle();
    h.click_label("Studio Monitor");
    h.settle();
    assert_eq!(h.app.view, View::Transfer);
    assert_eq!(
        h.app
            .data()
            .unwrap()
            .reading()
            .alignment
            .unwrap()
            .lag_frames,
        156
    );
    h.click_label("位相の遅延補正");
    assert!(h.app.chart.phase_align);
    h.press(Key::Num1);
    h.click_label("基準を固定");
    h.settle();
    h.click_label("現在の測定を基準にする");
    h.settle();
    assert!(h.app.baseline.is_some());
    h.app.notice = None;
    h.click_label("比較基準");
    h.settle();
    h.click_label("基準を消去");
    h.settle();
    assert!(h.app.baseline.is_none());
}

#[test]
fn keyboard_can_select_frames_and_enter_exact_times() {
    let mut h = Harness::new(true);
    h.press(Key::T);
    h.settle();
    assert_eq!(h.app.dialog, Some(Dialog::Region));
    h.click_label("フレーム");
    h.settle();
    assert!(h.labels.iter().any(|(t, _)| t == "32000"));
    h.click_label("時間");
    h.settle();
    h.click_label("00:00.000000");
    let ctrl = Modifiers {
        ctrl: true,
        command: true,
        ..Modifiers::default()
    };
    h.frame(RawInput {
        events: vec![
            Event::Key {
                key: Key::A,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: ctrl,
            },
            Event::Key {
                key: Key::A,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: ctrl,
            },
        ],
        ..Default::default()
    });
    h.paint(vec![Event::Text("1.25".into())]);
    h.press(Key::Enter);
    h.settle();
    assert!(h.app.dialog.is_none());
    assert_eq!(h.app.data().unwrap().reading().region, 10000..32000);
    assert_eq!(h.app.nav.cursor, 10000);
}

#[derive(Debug)]
struct DropFixture(PathBuf);

impl egui::DroppedFile for DropFixture {
    fn path(&self) -> &std::path::Path {
        &self.0
    }
    fn bytes(&self) -> std::result::Result<Vec<u8>, String> {
        panic!("The native application should always stream from a file")
    }
}

#[test]
fn dropped_audio_is_analyzed_without_playback_and_multiple_files_are_rejected() {
    let mut h = Harness::new(true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("音源.wav");
    let mut wav = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 32000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )
    .unwrap();
    for _ in 0..32000 {
        wav.write_sample(123i16).unwrap();
    }
    wav.finalize().unwrap();
    let drop = Arc::new(DropFixture(path));
    h.frame(RawInput {
        dropped_files: vec![drop.clone(), drop.clone()],
        ..Default::default()
    });
    assert!(h.app.notice.as_ref().unwrap().error);
    h.frame(RawInput {
        dropped_files: vec![drop],
        ..Default::default()
    });
    h.settle();
    assert!(h.app.audition.is_none());
    let file = &h.app.document.as_ref().unwrap().asset;
    assert_eq!(file.source.name(), "音源.wav");
    assert_eq!(file.channels, 1);
    assert_eq!(file.clip.duration(), 1.);
}

#[test]
fn scope_correlation_tracks_the_cursor_while_integrated_values_stay_fixed() {
    let mut h = Harness::new(true);
    let overall = h.app.data().unwrap().reading().levels.correlation;
    h.press(Key::Num3);
    assert!(h.labels.iter().any(|(t, _)| t == "表示区間の相関   +1.000"));
    h.app.seek(29500);
    h.paint(Vec::new());
    assert!(h.labels.iter().any(|(t, _)| t == "表示区間の相関   -1.000"));
    h.click_label("M / S 表示");
    assert!(h.labels.iter().any(|(s, _)| s == "Mid"));
    assert!(h.labels.iter().any(|(s, _)| s == "Side"));
    h.app.seek(8000);
    h.paint(Vec::new());
    assert!(h.labels.iter().any(|(t, _)| t == "表示区間の相関   —"));
    assert_eq!(overall, h.app.data().unwrap().reading().levels.correlation);
}

#[test]
fn pending_png_finishes_before_close_and_keeps_the_window_on_failure() {
    use eframe::App;
    let mut h = Harness::new(true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("測定.png");
    let run = |h: &mut Harness, mut input: RawInput| {
        input.screen_rect = Some(h.screen);
        h.app.raw_input_hook(&h.ctx, &mut input);
        let mut out = h.ctx.run_ui(input, |ui| {
            h.app.poll(ui.ctx());
            h.app.render(ui);
        });
        out.textures_delta.clear();
        out.viewport_output
            .remove(&egui::ViewportId::ROOT)
            .unwrap()
            .commands
    };
    // A drop while the dialog is settling must not replace the source
    // in the PNG. A second save encounters the first file as a collision.
    for collision in [false, true] {
        h.app.request_png = Some(path.clone());
        h.app.settled = 0;
        let mut input = RawInput::default();
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        input
            .dropped_files
            .push(Arc::new(DropFixture(path.clone())));
        let mut commands = run(&mut h, input);
        assert!(commands.contains(&ViewportCommand::CancelClose));
        assert!(h.app.job.is_none());
        for _ in 0..3 {
            if h.app.request_png.is_none() {
                break;
            }
            commands.extend(run(&mut h, RawInput::default()));
        }
        let callback = commands
            .into_iter()
            .find_map(|cmd| match cmd {
                ViewportCommand::Screenshot(cb) => Some(cb),
                _ => None,
            })
            .expect("a capture was requested");
        let before = std::fs::read(&path).ok();
        callback.complete(Arc::new(ColorImage::filled([12, 7], style::MINT)));
        let mut closed = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        while h.app.export.is_some() {
            assert!(Instant::now() < deadline);
            closed |= run(&mut h, RawInput::default()).contains(&ViewportCommand::Close);
            std::thread::yield_now();
        }
        assert_eq!(closed, !collision);
        assert_eq!(h.app.notice.as_ref().unwrap().error, collision);
        let after = std::fs::read(&path).unwrap();
        assert!(after.starts_with(b"\x89PNG\r\n\x1a\n"));
        if collision {
            assert_eq!(after, before.unwrap());
        }
    }
}
