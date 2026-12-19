use super::*;
use audio_analyzer::analysis::{BANDS, Spectrogram, color_db};
use eframe::egui::{ColorImage, Mesh, Shape, TextureOptions, epaint::Vertex};

const PALETTE: [(f32, [u8; 3]); 9] = [
    (-105., [13, 16, 28]),
    (-88., [23, 27, 53]),
    (-76., [46, 42, 100]),
    (-66., [78, 66, 160]),
    (-56., [140, 88, 196]),
    (-46., [207, 103, 168]),
    (-35., [250, 143, 105]),
    (-23., [255, 204, 110]),
    (-7., [255, 250, 203]),
];

fn heat(db: f32) -> Color {
    let next = PALETTE
        .partition_point(|(v, _)| *v < db)
        .clamp(1, PALETTE.len() - 1);
    let (a, left) = PALETTE[next - 1];
    let (b, right) = PALETTE[next];
    let f = ((db - a) / (b - a)).clamp(0., 1.);
    let [r, g, b]: [u8; 3] =
        std::array::from_fn(|i| (left[i] as f32 * (1. - f) + right[i] as f32 * f).round() as u8);
    Color::from_rgb(r, g, b)
}

impl Chart {
    fn image(&mut self, p: &Painter, r: Rect, map: &Spectrogram, zoom: Zoom, rotated: bool) {
        if map.columns.is_empty() {
            return;
        }
        if self.dirty || self.texture.is_none() {
            let colors: [Color; 256] = std::array::from_fn(|i| heat(color_db(i as u8)));
            // Store frequency horizontally, time vertically. One texture can
            // serve both orientations without transposing on each redraw.
            let pixels = map
                .columns
                .iter()
                .flatten()
                .map(|&v| colors[v as usize])
                .collect();
            let image = ColorImage::new([BANDS, map.columns.len()], pixels);
            if let Some(t) = &mut self.texture {
                t.set(image, TextureOptions::LINEAR);
            } else {
                self.texture = Some(p.ctx().load_texture(
                    "spectrogram",
                    image,
                    TextureOptions::LINEAR,
                ));
            }
            self.dirty = false;
        }
        let id = self.texture.as_ref().unwrap().id();
        let mut mesh = Mesh::with_texture(id);
        // Include edge strips to match the true centers of the first and
        // last analysis windows when the region has only a few windows.
        let mut last = 0.;
        for time in [map.margin, 1. - map.margin, 1.] {
            if time <= last {
                continue;
            }
            let start = mesh.vertices.len() as u32;
            for (f, t) in [(0., last), (1., last), (1., time), (0., time)] {
                let pos = if rotated {
                    pos2(r.left() + t * r.width(), r.bottom() - f * r.height())
                } else {
                    pos2(r.left() + f * r.width(), r.top() + t * r.height())
                };
                mesh.vertices.push(Vertex {
                    pos,
                    uv: pos2(zoom.at(f), map.uv(t)),
                    color: Color::WHITE,
                });
            }
            mesh.add_triangle(start, start + 1, start + 2);
            mesh.add_triangle(start, start + 2, start + 3);
            last = time;
        }
        p.add(Shape::mesh(mesh));
    }
}

fn trace(p: &Painter, r: Rect, points: Vec<Pos2>, color: Color, fill: u8) {
    if points.len() < 2 {
        return;
    }
    let mut mesh = Mesh::default();
    for (i, &pt) in points.iter().enumerate() {
        let strength = 1. - 0.6 * (pt.y - r.top()) / r.height();
        mesh.colored_vertex(
            pt,
            Color::from_rgba_unmultiplied(
                color.r(),
                color.g(),
                color.b(),
                (fill as f32 * strength) as u8,
            ),
        );
        mesh.colored_vertex(
            pos2(pt.x, r.bottom()),
            Color::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 2),
        );
        if i > 0 {
            let idx = 2 * i as u32;
            mesh.add_triangle(idx - 2, idx - 1, idx);
            mesh.add_triangle(idx - 1, idx, idx + 1);
        }
    }
    p.add(Shape::mesh(mesh));
    p.add(Shape::line(points, Stroke::new(1.65, color)));
}

fn marker(p: &Painter, pt: Pos2, color: Color) {
    p.circle_filled(pt, 4.8, PLOT);
    p.circle_filled(pt, 3.1, color);
}

impl Studio {
    pub(super) fn spectrum(&mut self, ui: &Ui, bounds: Rect, data: &Data) {
        let doc = data.reading();
        let spec = &doc.spectrum;
        let p = ui.painter();
        let waterfall = if bounds.height() >= 320. {
            (bounds.height() * 0.22).clamp(72., 155.)
        } else {
            0.
        };
        let r = rect(
            bounds.left() + 57.,
            bounds.top() + 21.,
            bounds.width() - 84.,
            bounds.height() - 79. - waterfall,
        );
        let map = rect(r.left(), r.bottom() + 30., r.width(), waterfall);
        let area = if waterfall > 0. { r.union(map) } else { r };
        let cursor = probe(ui, area, spec.format, &mut self.nav);
        let axis = Axis::new(r, spec.format, self.nav.freq);
        p.rect_filled(r, 4., PLOT);
        let floor = self.chart.floor;
        let y_step = if r.height() < 242. {
            -floor / 3.
        } else {
            -floor / 6.
        };
        y_grid(p, r, floor, 0., y_step);
        axis.grid(p, true);
        p.text(
            pos2(r.left() - 11., r.top() - 16.),
            Align2::RIGHT_CENTER,
            "dBFS",
            mono(10.5),
            MUTED,
        );
        let clipped = p.with_clip_rect(r.expand(1.));
        let mut show = self.chart.show;
        if !spec.format.stereo() {
            show = [true, false];
        }
        if waterfall > 0. {
            self.chart.image(p, map, &doc.map, self.nav.freq, false);
        }
        let current = trace::Trace::cached(
            &mut self.chart.current,
            spec.bin_hz(),
            self.chart.smooth,
            spec.bins.iter().map(|b| b.db),
        );
        for i in [1, 0] {
            if !show[i] {
                continue;
            }
            let points = current.curve(Some(i), axis, floor);
            trace(&clipped, r, points, PAIR[i], if i == 0 { 80 } else { 61 });
        }
        let reference = self.baseline.as_ref().filter(|b| b.visible).map(|base| {
            let trace = &base.trace;
            trace::Trace::cached(
                &mut self.chart.reference,
                trace.format.rate() as f32 / trace.size.get() as f32,
                self.chart.smooth,
                trace.db.iter().copied(),
            )
        });
        if let Some(base) = reference {
            let channel = if show[0] && show[1] {
                None
            } else {
                Some(usize::from(show[1]))
            };
            let pts = base.curve(channel, axis, floor);
            if pts.len() > 1 {
                clipped.extend(Shape::dashed_line(&pts, Stroke::new(1.5, AMBER), 6., 3.5));
            }
        }
        if waterfall > 0. {
            border(p, map, 2., LINE);
            for (t, align) in [
                (0., Align2::RIGHT_TOP),
                (0.5, Align2::RIGHT_CENTER),
                (1., Align2::RIGHT_BOTTOM),
            ] {
                let seconds = spec.format.seconds(doc.region.len()) as f32 * t;
                let seconds = if data.live() {
                    seconds - spec.format.seconds(doc.region.len()) as f32
                } else {
                    seconds + spec.format.seconds(doc.region.start) as f32
                };
                let label = if seconds.abs() >= 100. {
                    format!("{seconds:.0}s")
                } else {
                    format!("{seconds:.1}s")
                };
                p.text(
                    pos2(map.left() - 10., map.top() + t * map.height()),
                    align,
                    label,
                    mono(10.5),
                    MUTED,
                );
            }
            if !data.live()
                && doc.region.contains(&self.nav.cursor)
                && self.nav.cursor > doc.region.start
            {
                let y = map.top()
                    + map.height() * (self.nav.cursor - doc.region.start) as f32
                        / doc.region.len() as f32;
                line(p, pos2(map.left(), y), pos2(map.right(), y), MAIN);
            }
        }
        if let Some(hz) = cursor {
            let x = axis.x(hz);
            guide(p, area, x);
            let mut rows = vec![(frequency(hz), MAIN), (note(hz), TEXT)];
            if hz < spec.bin_hz() {
                rows.push(("FFT 分解能未満".into(), MUTED));
            } else if let Some(levels) = current.at(hz) {
                for (i, c) in PAIR
                    .iter()
                    .copied()
                    .enumerate()
                    .take(spec.format.channels())
                {
                    let label = if spec.format.stereo() {
                        ["L", "R"][i]
                    } else {
                        "M"
                    };
                    let level = levels[i];
                    rows.push((format!("{label}  {} dBFS", db(level)), c));
                    if show[i] && level >= floor {
                        marker(p, pos2(x, y_at(r, level.min(0.), floor, 0.)), c);
                    }
                    if let Some(v) = reference.and_then(|base| base.at(hz)) {
                        rows.push((format!("  Δ {:+.1} dB", level - v[i]), AMBER));
                    }
                }
            }
            tip(p, r, pos2(x, r.top() + 16.), &rows);
        } else if let Some(peak) = doc.peaks.iter().find(|peak| {
            let x = axis.x(peak.hz);
            show[peak.channel - 1] && x > r.left() && x < r.right() && peak.dbfs > floor
        }) {
            let x = axis.x(peak.hz);
            let level = current
                .at(peak.hz)
                .map_or(peak.dbfs, |v| v[peak.channel - 1]);
            let y = y_at(r, level, floor, 0.).clamp(r.top(), r.bottom());
            let c = PAIR[peak.channel - 1];
            marker(p, pos2(x, y), c);
            let text = format!("{}   {:.1} dBFS", frequency(peak.hz), peak.dbfs);
            let w = p.layout_no_wrap(text.clone(), mono(11.5), c).size().x + 18.;
            let left = if x + w + 13. > r.right() {
                x - w - 8.
            } else {
                x + 8.
            };
            let box_rect = rect(left, (y - 33.).max(r.top() + 4.), w, 23.);
            p.rect_filled(box_rect, 5., FIELD);
            border(p, box_rect, 5., LINE);
            p.text(
                box_rect.center(),
                Align2::CENTER_CENTER,
                text,
                mono(11.5),
                c,
            );
        }
        let smooth = if self.chart.smooth == 0 {
            "Raw".into()
        } else {
            format!("1/{} oct", self.chart.smooth)
        };
        let foot = bounds.bottom() - 14.;
        p.text(
            pos2(r.left(), foot),
            Align2::LEFT_CENTER,
            format!("Hann    ·    {:.2} Hz/bin    ·    {smooth}", spec.bin_hz()),
            mono(10.8),
            MUTED,
        );
        if r.width() > 550. {
            let hint = if self.nav.fixed_hz.is_some() {
                "クリックで固定解除"
            } else {
                "クリックで周波数を固定   ·   ホイールで拡大"
            };
            p.text(
                pos2(r.right(), foot),
                Align2::RIGHT_CENTER,
                hint,
                font(11.5),
                MUTED,
            );
        }
    }

    pub(super) fn spectrogram(&mut self, ui: &Ui, bounds: Rect, data: &Data) {
        let doc = data.reading();
        let p = ui.painter();
        let r = rect(
            bounds.left() + 60.,
            bounds.top() + 13.,
            bounds.width() - 86.,
            bounds.height() - 76.,
        );
        let format = doc.spectrum.format;
        let (hover, seek) = seek_plot(ui, r, doc, !data.live());
        if let Some(point) = hover {
            let scroll = ui.input(|i| i.smooth_scroll_delta().y);
            if scroll.abs() > 0.01 {
                self.nav.freq.zoom(
                    (r.bottom() - point.y) / r.height(),
                    (-0.004 * scroll).exp(),
                    0.05,
                );
            }
        }
        self.chart.image(p, r, &doc.map, self.nav.freq, true);
        let octaves = (high_hz(format) / LOW_HZ).log2();
        for hz in [
            20., 50., 100., 200., 500., 1000., 2000., 5000., 10000., 20000.,
        ] {
            let y = r.bottom() - self.nav.freq.unit((hz / LOW_HZ).log2() / octaves) * r.height();
            if y >= r.top() - 0.1 && y <= r.bottom() + 0.1 {
                p.text(
                    pos2(r.left() - 10., y),
                    Align2::RIGHT_CENTER,
                    tick_hz(hz),
                    mono(12.),
                    TEXT,
                );
                line(
                    p,
                    pos2(r.left(), y),
                    pos2(r.right(), y),
                    Color::from_white_alpha(30),
                );
            }
        }
        border(p, r, 2., LINE);
        times(p, r, doc);
        if !data.live() {
            let t =
                self.nav.cursor.saturating_sub(doc.region.start) as f32 / doc.region.len() as f32;
            if (0.0..=1.).contains(&t) {
                guide(p, r, r.left() + r.width() * t);
            }
        }
        if let Some(at) = hover {
            guide(p, r, at.x);
            line(p, pos2(r.left(), at.y), pos2(r.right(), at.y), MAIN);
            let t = (at.x - r.left()) / r.width();
            let f = self.nav.freq.at((r.bottom() - at.y) / r.height());
            let hz = LOW_HZ * (octaves * f).exp2();
            let sec =
                format.seconds(doc.region.start) + format.seconds(doc.region.len()) * f64::from(t);
            let mut rows = vec![(time(sec), MAIN), (frequency(hz), MINT)];
            let columns = &doc.map.columns;
            if hz < doc.spectrum.bin_hz() {
                rows.push(("FFT 分解能未満".into(), MUTED));
            } else if let Some(col) = columns.get((doc.map.uv(t) * columns.len() as f32) as usize) {
                let code = col[((f * BANDS as f32) as usize).min(BANDS - 1)];
                let level = match code {
                    0 => "≤ −120 dBFS".into(),
                    255 => "≥ 0 dBFS".into(),
                    _ => format!("{:.1} dBFS", color_db(code)),
                };
                rows.push((level, AMBER));
            }
            tip(p, r, at, &rows);
        }
        let y = bounds.bottom() - 19.;
        for i in 0..164 {
            let c = heat(-105. + i as f32 * 0.6);
            p.rect_filled(rect(r.left() + 47. + i as f32, y - 4., 1.5, 8.), 0., c);
        }
        p.text(
            pos2(r.left(), y),
            Align2::LEFT_CENTER,
            "−105",
            mono(11.),
            MUTED,
        );
        p.text(
            pos2(r.left() + 220., y),
            Align2::LEFT_CENTER,
            "−7 dBFS",
            mono(11.),
            TEXT,
        );
        if r.width() > 525. {
            p.text(
                pos2(r.right(), y),
                Align2::RIGHT_CENTER,
                "縦軸 Hz   ·   ホイールで帯域を拡大",
                font(12.),
                MUTED,
            );
        }
        if let Some(pos) = seek {
            self.seek(pos);
        }
    }
}
