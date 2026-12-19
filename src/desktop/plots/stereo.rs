use super::super::style::Button;
use super::*;
use audio_analyzer::{Frame, analysis::Envelope};
use eframe::egui::{Mesh, Shape};

pub(in crate::desktop) fn vectorscope(p: &Painter, r: Rect, frames: &[Frame], labels: bool) {
    let c = r.center();
    let radius = (r.width().min(r.height()) * 0.5 - if labels { 23. } else { 2. }).max(1.);
    let pt = |x: f32, y: f32| c + vec2(x * radius, y * radius);
    for k in [0.5, 1.] {
        p.circle_stroke(c, radius * k, Stroke::new(1., LINE));
    }
    for (x, y) in [(1., 0.), (0., 1.), (0.707, 0.707), (-0.707, 0.707)] {
        line(p, pt(-x, -y), pt(x, y), LINE);
    }
    if labels {
        for (x, y, text) in [
            (0., -1., "M"),
            (-1., 0., "−S"),
            (1., 0., "+S"),
            (-0.707, -0.707, "L"),
            (0.707, -0.707, "R"),
        ] {
            p.text(
                pt(x, y) + vec2(x, y) * 13.,
                Align2::CENTER_CENTER,
                text,
                mono(12.),
                TEXT,
            );
        }
        for i in 0..72 {
            let angle = i as f32 * std::f32::consts::TAU / 72.;
            let (x, y) = angle.sin_cos();
            line(
                p,
                pt(x, y),
                pt(x, y) - vec2(x, y) * if i % 3 == 0 { 5. } else { 2. },
                LINE,
            );
        }
    }
    let max = frames
        .iter()
        .flat_map(|v| v.iter())
        .fold(0f32, |a, b| a.max(b.abs()));
    if max < 1e-6 {
        return;
    }
    let mut mesh = Mesh::default();
    let size = if labels { 1.6 } else { 1. };
    let stride = frames
        .len()
        .div_ceil(if labels { 3600 } else { 650 })
        .max(1);
    let scale = 0.48 / max.max(0.02);
    for chunk in frames.chunks(stride) {
        let mut frame = chunk[0];
        for &v in chunk {
            if v[0].abs().max(v[1].abs()) > frame[0].abs().max(frame[1].abs()) {
                frame = v;
            }
        }
        let [l, r] = frame;
        let point = pt((r - l) * scale, -(l + r) * scale);
        let color = if l * r < 0. {
            Color::from_rgba_unmultiplied(185, 157, 255, 116)
        } else {
            Color::from_rgba_unmultiplied(84, 235, 195, 110)
        };
        mesh.add_colored_rect(Rect::from_center_size(point, vec2(size, size)), color);
    }
    p.add(Shape::mesh(mesh));
}

fn scope_trace(p: &Painter, r: Rect, frames: &[Frame], index: usize, ms: bool, color: Color) {
    let n = r.width() as usize;
    if n < 1 || frames.is_empty() {
        return;
    }
    let mut path = Vec::new();
    let mut draw = Vec::new();
    for x in 0..n {
        let begin = x * frames.len() / n;
        let end = ((x + 1) * frames.len() / n).max(begin + 1);
        let column = &frames[begin..end];
        let envelope = if !ms {
            Envelope::measure(column)
        } else {
            let mut env = Envelope::default();
            for &[l, r] in column {
                let v = if index == 0 {
                    (l + r) * 0.5
                } else {
                    (r - l) * 0.5
                };
                env.min[index] = env.min[index].min(v);
                env.max[index] = env.max[index].max(v);
            }
            env
        };
        let x = r.left() + x as f32;
        let a = pos2(x, y_at(r, envelope.max[index], -1., 1.));
        let b = pos2(x, y_at(r, envelope.min[index], -1., 1.));
        path.push(a);
        draw.push(b);
    }
    path.extend(draw.into_iter().rev());
    p.with_clip_rect(r)
        .add(Shape::line(path, Stroke::new(1.25, color)));
}

impl Studio {
    pub(super) fn stereo(&mut self, ui: &Ui, bounds: Rect, data: &Data) {
        let p = ui.painter();
        let reading = data.reading();
        let stereo = reading.spectrum.format.stereo();
        let samples = data.scope(self.nav.cursor);
        let split = if stereo { bounds.width() * 0.48 } else { 0. };
        let view = rect(
            bounds.left() + 19.,
            bounds.top() + 14.,
            split - 29.,
            bounds.height() - 60.,
        );
        if stereo {
            p.rect_filled(view, 7., PLOT);
            vectorscope(p, view, samples, true);
            let r = audio_analyzer::analysis::stereo_correlation(samples);
            let v = r.map_or("—".into(), |x| format!("{x:+.3}"));
            p.text(
                view.center_bottom() + vec2(0., 21.),
                Align2::CENTER_CENTER,
                format!("表示区間の相関   {v}"),
                mono(13.),
                if r.is_some_and(|r| r < 0.) { RED } else { MINT },
            );
        }
        let area = rect(
            bounds.left() + split + 10.,
            bounds.top() + 14.,
            bounds.width() - split - 33.,
            bounds.height() - 60.,
        );
        if stereo
            && Button::new(if self.chart.mid_side {
                "L / R 表示"
            } else {
                "M / S 表示"
            })
            .tone(Tone::Field)
            .show(ui, rect(area.right() - 112., area.top(), 112., 28.), "ms")
            .clicked()
        {
            self.chart.mid_side = !self.chart.mid_side;
        }
        let ms = self.chart.mid_side && stereo;
        p.text(
            area.left_top() + vec2(4., 14.),
            Align2::LEFT_CENTER,
            format!(
                "{:.0} ms",
                reading.spectrum.format.seconds(samples.len()) * 1000.
            ),
            mono(12.),
            MUTED,
        );
        let height = (area.height() - 43.) / if stereo { 2. } else { 1. };
        for (i, c) in PAIR
            .into_iter()
            .enumerate()
            .take(reading.spectrum.format.channels())
        {
            let r = rect(
                area.left() + 26.,
                area.top() + 36. + i as f32 * (height + 6.),
                area.width() - 26.,
                height,
            );
            p.rect_filled(r, 6., PLOT);
            for tick in 1..10 {
                let x = r.left() + r.width() * tick as f32 / 10.;
                line(p, pos2(x, r.top()), pos2(x, r.bottom()), GRID);
            }
            line(p, r.left_center(), r.right_center(), LINE);
            scope_trace(p, r, samples, i, ms, c);
            let label = if !stereo {
                "M"
            } else if ms {
                ["M", "S"][i]
            } else {
                ["L", "R"][i]
            };
            p.text(
                r.left_center() - vec2(14., 0.),
                Align2::CENTER_CENTER,
                label,
                mono(13.),
                c,
            );
        }
        p.text(
            area.center_bottom() + vec2(0., 21.),
            Align2::CENTER_CENTER,
            if data.live() {
                "直近の入力波形"
            } else {
                "下の波形をクリックして位置を変更"
            },
            font(12.),
            MUTED,
        );
    }
}
