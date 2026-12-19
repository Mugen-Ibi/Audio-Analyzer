//! Frequency, time and stereo plots with shared axes and hover interactions.

mod levels;
mod response;
mod spectrum;
mod stereo;
mod trace;

use super::{Data, Studio, View, model::Zoom, style::*};
use audio_analyzer::{
    Format,
    analysis::{LOW_HZ, Reading, high_hz},
};
use eframe::egui::{
    self, Align2, Color32 as Color, CursorIcon, Painter, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2,
};

pub(super) struct Chart {
    pub show: [bool; 2],
    pub smooth: usize,
    pub floor: f32,
    pub phase_align: bool,
    pub threshold: f32,
    pub mid_side: bool,
    pub texture: Option<egui::TextureHandle>,
    pub dirty: bool,
    current: Option<trace::Trace>,
    reference: Option<trace::Trace>,
}

impl Default for Chart {
    fn default() -> Self {
        Self {
            show: [true, true],
            smooth: 12,
            floor: -90.,
            phase_align: false,
            threshold: 0.4,
            mid_side: false,
            texture: None,
            dirty: true,
            current: None,
            reference: None,
        }
    }
}

impl Chart {
    pub(super) fn forget_reference(&mut self) {
        self.reference = None;
    }
    pub fn invalidate(&mut self) {
        self.dirty = true;
        self.current = None;
    }
    pub fn reset_source(&mut self) {
        self.show = [true, true];
        self.phase_align = false;
        self.invalidate();
    }
}

impl Studio {
    pub(super) fn plot(&mut self, ui: &Ui, r: Rect, data: &Data) {
        if data.stale() || data.reading().spectrum.windows == 0 {
            let text = if data.stale() {
                "入力の更新を待っています"
            } else {
                "解析窓にサンプルを収集中…"
            };
            ui.painter()
                .text(r.center(), Align2::CENTER_CENTER, text, font(15.), MUTED);
            return;
        }
        match self.view {
            View::Spectrum => self.spectrum(ui, r, data),
            View::Spectrogram => self.spectrogram(ui, r, data),
            View::Stereo => self.stereo(ui, r, data),
            View::Transfer => self.response(ui, r, data),
            View::Loudness => self.loudness(ui, r, data),
        }
    }
}

#[derive(Clone, Copy)]
struct Axis {
    bounds: Rect,
    zoom: Zoom,
    octaves: f32,
}

impl Axis {
    fn new(bounds: Rect, format: Format, zoom: Zoom) -> Self {
        Self {
            bounds,
            zoom,
            octaves: (high_hz(format) / LOW_HZ).log2(),
        }
    }
    fn x(self, hz: f32) -> f32 {
        self.bounds.left()
            + self.zoom.unit((hz / LOW_HZ).log2() / self.octaves) * self.bounds.width()
    }
    fn hz(self, x: f32) -> f32 {
        let t = (x - self.bounds.left()) / self.bounds.width();
        LOW_HZ * (self.octaves * self.zoom.at(t)).exp2()
    }
    fn grid(self, p: &Painter, labels: bool) {
        let r = self.bounds;
        let mut last = r.left() - 100.;
        let dense = self.zoom.span < 0.48;
        if self.zoom.span < 0.16 {
            let a = self.hz(r.left());
            let b = self.hz(r.right());
            let step = nice_step((b - a) / (r.width() / 64.));
            let start = (a / step).ceil();
            for i in 0..80 {
                let t = (start + i as f32) * step;
                if t > b {
                    break;
                }
                let x = self.x(t);
                line(p, pos2(x, r.top()), pos2(x, r.bottom()), GRID);
                if labels && x - last > 46. {
                    let text = if step < 1. {
                        format!("{t:.1}")
                    } else {
                        format!("{t:.0}")
                    };
                    p.text(
                        pos2(x, r.bottom() + 13.),
                        Align2::CENTER_CENTER,
                        text,
                        mono(11.),
                        MUTED,
                    );
                    last = x;
                }
            }
            return;
        }
        let mut base = 10.;
        while base < 24000. {
            for step in 1..10 {
                let hz = step as f32 * base;
                let x = self.x(hz);
                if x < r.left() - 0.5 || x > r.right() + 0.5 {
                    continue;
                }
                let key = matches!(step, 1 | 2 | 5);
                let major = key || dense;
                line(
                    p,
                    pos2(x, r.top()),
                    pos2(x, r.bottom()),
                    if major {
                        LINE
                    } else {
                        GRID.gamma_multiply(0.72)
                    },
                );
                if labels && major && x - last > if dense { 49. } else { 36. } {
                    let label = tick_hz(hz);
                    p.text(
                        pos2(x, r.bottom() + 13.),
                        Align2::CENTER_CENTER,
                        label,
                        mono(11.5),
                        MUTED,
                    );
                    last = x;
                }
            }
            base *= 10.;
        }
    }
}

pub(super) fn nice_step(raw: f32) -> f32 {
    let decade = 10f32.powf(raw.max(0.00001).log10().floor());
    [1., 2., 5., 10.]
        .into_iter()
        .find(|f| f * decade >= raw)
        .unwrap_or(10.)
        * decade
}

fn tick_hz(hz: f32) -> String {
    if hz >= 1000. {
        format!("{}k", hz / 1000.)
    } else {
        format!("{hz:.0}")
    }
}

fn y_at(r: Rect, v: f32, min: f32, max: f32) -> f32 {
    r.bottom() - (v - min) / (max - min) * r.height()
}

fn y_grid(p: &Painter, r: Rect, min: f32, max: f32, step: f32) {
    let mut value = (min / step).ceil() * step;
    while value <= max + 0.001 {
        let y = y_at(r, value, min, max);
        line(
            p,
            pos2(r.left(), y),
            pos2(r.right(), y),
            if value.abs() < 0.01 { LINE } else { GRID },
        );
        let label = if step.fract() != 0. {
            format!("{value:.1}")
        } else {
            format!("{value:.0}")
        };
        p.text(
            pos2(r.left() - 11., y),
            Align2::RIGHT_CENTER,
            label,
            mono(11.5),
            MUTED,
        );
        value += step;
    }
}

/// Shared pan and zoom for all plots with a horizontal frequency axis.
fn probe(ui: &Ui, bounds: Rect, format: Format, nav: &mut super::Navigation) -> Option<f32> {
    let response = ui.interact(
        bounds,
        ui.scope_id().with("freq-probe"),
        Sense::click_and_drag(),
    );
    let hover = response.hover_pos();
    if let Some(point) = hover {
        let scroll = ui.input(|i| i.smooth_scroll_delta().y);
        if scroll.abs() > 0.01 {
            nav.freq.zoom(
                (point.x - bounds.left()) / bounds.width(),
                (-0.004 * scroll).exp(),
                0.025,
            );
        }
    }
    if response.dragged() {
        nav.freq.pan(-response.drag_delta().x / bounds.width());
    }
    let axis = Axis::new(bounds, format, nav.freq);
    if response.double_clicked() {
        nav.freq = Zoom::default();
        nav.fixed_hz = None;
    } else if response.clicked() {
        nav.fixed_hz = if nav.fixed_hz.is_some() {
            None
        } else {
            hover.map(|p| axis.hz(p.x))
        };
    }
    response.on_hover_cursor(CursorIcon::Crosshair);
    nav.fixed_hz
        .or_else(|| hover.map(|p| axis.hz(p.x)))
        .filter(|hz| {
            let x = axis.x(*hz);
            x >= bounds.left() && x <= bounds.right()
        })
}

fn guide(p: &Painter, r: Rect, x: f32) {
    p.line_segment(
        [pos2(x, r.top()), pos2(x, r.bottom())],
        Stroke::new(1., MAIN.gamma_multiply(0.65)),
    );
}

fn tip(p: &Painter, bounds: Rect, near: Pos2, rows: &[(String, Color)]) {
    let w = rows
        .iter()
        .map(|(s, c)| p.layout_no_wrap(s.clone(), mono(12.), *c).size().x)
        .fold(0., f32::max)
        + 23.;
    let h = rows.len() as f32 * 19. + 15.;
    let left = if near.x + w + 15. > bounds.right() {
        near.x - w - 12.
    } else {
        near.x + 12.
    };
    let top = near.y.min(bounds.bottom() - h - 3.).max(bounds.top() + 3.);
    let frame = rect(left.max(bounds.left()), top, w, h);
    p.rect_filled(frame, 6., Color::from_rgb(30, 36, 46));
    border(p, frame, 6., Color::from_rgb(71, 82, 99));
    for (i, (s, c)) in rows.iter().enumerate() {
        p.text(
            frame.left_top() + vec2(11., 17. + i as f32 * 19.),
            Align2::LEFT_CENTER,
            s,
            mono(12.),
            *c,
        );
    }
}

fn times(p: &Painter, r: Rect, data: &Reading) {
    let format = data.spectrum.format;
    let a = format.seconds(data.region.start);
    let b = format.seconds(data.region.end);
    let step = f64::from(nice_step((b - a) as f32 / (r.width() / 88.)).max(0.001));
    let first = (a / step).ceil();
    for i in 0..64 {
        let t = (first + f64::from(i)) * step;
        if t > b {
            break;
        }
        let x = r.left() + r.width() * ((t - a) / (b - a)) as f32;
        let s = time(t);
        let label = if step >= 1. { &s[..s.len() - 4] } else { &s };
        let pad = label.len() as f32 * 3.4;
        p.text(
            pos2(x.min(r.right() - pad), r.bottom() + 16.),
            Align2::CENTER_CENTER,
            label,
            mono(11.),
            MUTED,
        );
    }
}

fn seek_plot(ui: &Ui, r: Rect, doc: &Reading, enabled: bool) -> (Option<Pos2>, Option<usize>) {
    let response = ui
        .interact(r, ui.scope_id().with("time-plot"), Sense::click())
        .on_hover_cursor(CursorIcon::Crosshair);
    let point = response.hover_pos();
    let seek = point.filter(|_| enabled && response.clicked()).map(|p| {
        doc.region.start
            + ((p.x - r.left()) / r.width() * (doc.region.len() - 1) as f32).round() as usize
    });
    (point, seek)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn logarithmic_axis_round_trips_after_zoom() {
        let r = rect(55., 10., 902., 300.);
        for rate in [8000, 48000, 192000] {
            let f = Format::new(rate, true).unwrap();
            for z in [
                Zoom::default(),
                Zoom {
                    start: 0.2,
                    span: 0.4,
                },
            ] {
                let axis = Axis::new(r, f, z);
                for x in [r.left(), r.center().x, r.right()] {
                    assert!((axis.x(axis.hz(x)) - x).abs() < 0.01);
                }
            }
        }
    }
}
