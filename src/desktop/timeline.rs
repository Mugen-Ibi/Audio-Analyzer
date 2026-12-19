//! Non-destructive time selection and audition share one sample coordinate
//! system. An end point is exclusive, including the right edge of the clip.

use super::{Data, Studio, inspector::event_label, model::Zoom, plots::nice_step, style::*};
use audio_analyzer::{
    Format,
    analysis::{Envelope, Finding, Kind},
    device::MEMORY_SECONDS,
};
use eframe::egui::{
    self, Align2, Color32 as Color, CursorIcon, Painter, Rect, Sense, Shape, Stroke, Ui,
    WidgetInfo, pos2, vec2,
};
use lucide_icons::Icon;
use std::ops::Range;

#[derive(Clone, Copy)]
struct Span {
    bounds: Rect,
    first: usize,
    len: usize,
}

impl Span {
    fn new(bounds: Rect, total: Range<usize>, zoom: Zoom) -> Self {
        let first = total.start
            + ((total.len() as f64 * f64::from(zoom.start)).round() as usize).min(total.len() - 1);
        let len = ((total.len() as f64 * f64::from(zoom.span)).round() as usize)
            .clamp(1, total.end - first);
        Self { bounds, first, len }
    }
    fn x(self, index: usize) -> f32 {
        self.bounds.left()
            + self.bounds.width() * ((index as f64 - self.first as f64) / self.len as f64) as f32
    }
    fn at(self, x: f32) -> usize {
        let t = ((x - self.bounds.left()) / self.bounds.width()).clamp(0., 1.);
        self.first + (self.len as f64 * f64::from(t)).round() as usize
    }
    fn end(self) -> usize {
        self.first + self.len
    }

    /// Coalesce overlapping screen marks of the same type. A damaged hour
    /// can contain tens of thousands of events in just a thousand pixels.
    /// Keep their original sample positions and counts in the reading.
    fn marks(self, findings: &[Finding], kind: Kind) -> Vec<Range<f32>> {
        let mut runs = Vec::<Range<f32>>::new();
        for event in findings {
            if event.start >= self.end() {
                break;
            }
            if event.kind != kind || event.end <= self.first {
                continue;
            }
            let x = self.x(event.start.max(self.first));
            let end = self
                .x(event.end.min(self.end()))
                .max(x + 3.)
                .min(self.bounds.right());
            if let Some(prev) = runs.last_mut()
                && x <= prev.end
            {
                prev.end = prev.end.max(end);
            } else {
                runs.push(x..end);
            }
        }
        runs
    }
}

impl Studio {
    pub(super) fn timeline(&mut self, ui: &mut Ui, outer: Rect, data: &Data) {
        let narrow = outer.width() < 950.;
        let indent = if narrow { 14. } else { 22. };
        let r = outer.shrink2(vec2(indent, 0.));
        let head = if r.height() < 145. { 43. } else { 52. };
        let bounds = rect(r.left(), r.top() + head, r.width(), r.height() - head - 27.);
        let top = rect(r.left(), r.top(), r.width(), head);
        let format = data.reading().spectrum.format;
        let total = match data {
            Data::File(doc) => {
                self.transport(ui, top, data);
                doc.asset.clip.all()
            }
            Data::Live(live) => {
                let p = ui.painter();
                let y = top.center().y;
                p.circle_filled(pos2(top.left() + 5., y), 4., RED);
                p.text(
                    pos2(top.left() + 19., y),
                    Align2::LEFT_CENTER,
                    format!("LIVE　{}", time(format.seconds(live.reading.region.end))),
                    number(14.),
                    MAIN,
                );
                p.text(
                    pos2(top.right(), y),
                    Align2::RIGHT_CENTER,
                    format!("停止すると直近 {MEMORY_SECONDS} 秒を解析できます"),
                    font(13.),
                    TEXT,
                );
                if Button::new("破棄して戻る")
                    .tip("今回の入力を破棄し、前の音源と表示に戻る")
                    .icon(Icon::Undo2)
                    .tone(Tone::Field)
                    .disabled(self.session.as_ref().is_some_and(super::Session::stopping))
                    .show(
                        ui,
                        rect(top.left() + 186., y - 14., 126., 28.),
                        "discard-input",
                    )
                    .clicked()
                {
                    self.stop_capture(super::Stop::Discard);
                }
                live.reading.region.clone()
            }
        };
        if total.is_empty() {
            return;
        }
        let span = Span::new(bounds, total.clone(), self.nav.time);
        let hover = if data.live() {
            None
        } else {
            self.scrub(ui, span, total.len())
        };
        let p = ui.painter();
        p.rect_filled(bounds, 4., PLOT);
        axes(p, span, format);
        waveform(p, span, data);
        if let Data::File(doc) = data {
            let clip = p.with_clip_rect(bounds);
            if let Some((a, b)) = self.nav.drag {
                highlight(&clip, span, a.min(b)..a.max(b));
            } else if data.selected() {
                highlight(&clip, span, doc.reading().region.clone());
            }
            for kind in [Kind::Quiet, Kind::Cancellation, Kind::FullScale] {
                let (_, color, _) = event_label(kind);
                for run in span.marks(&doc.full.findings, kind) {
                    clip.rect_filled(
                        rect(run.start, bounds.top(), run.end - run.start, 3.),
                        1.,
                        color,
                    );
                }
            }
            if let Some(index) = hover {
                let x = span.x(index);
                line(&clip, pos2(x, bounds.top()), pos2(x, bounds.bottom()), TEXT);
                let label = time(format.seconds(index));
                let size = vec2(84., 21.);
                let at = pos2(
                    x.clamp(bounds.left() + 44., bounds.right() - 44.),
                    bounds.top() + 13.,
                );
                p.rect_filled(Rect::from_center_size(at, size), 4., FIELD);
                p.text(at, Align2::CENTER_CENTER, label, mono(11.5), MAIN);
            }
            if (span.first..=span.end()).contains(&self.nav.cursor) {
                let x = span.x(self.nav.cursor);
                let edge = pos2(x, bounds.top() - 2.);
                line(p, edge, pos2(x, bounds.bottom()), MAIN);
                p.add(Shape::convex_polygon(
                    vec![
                        edge - vec2(4.5, 0.),
                        edge + vec2(4.5, 0.),
                        edge + vec2(0., 6.),
                    ],
                    MAIN,
                    Stroke::NONE,
                ));
            }
            if self.nav.time.span < 0.999 {
                let strip = rect(bounds.left(), outer.bottom() - 6., bounds.width(), 4.);
                p.rect_filled(strip, 2., FIELD);
                let size = (strip.width() * self.nav.time.span).max(4.);
                let origin = strip.left()
                    + (strip.width() - size) * self.nav.time.start / (1. - self.nav.time.span);
                p.rect_filled(rect(origin, strip.top(), size, 4.), 2., MUTED);
                let response = ui.interact(
                    strip.expand2(vec2(0., 3.)),
                    ui.scope_id().with("scroll-time"),
                    Sense::click_and_drag(),
                );
                if (response.dragged() || response.clicked())
                    && let Some(point) = response.interact_pointer_pos()
                {
                    self.nav.time.start = ((point.x - strip.left()) / strip.width()
                        - self.nav.time.span * 0.5)
                        .clamp(0., 1. - self.nav.time.span);
                }
                response.on_hover_cursor(CursorIcon::Grab);
            }
        }
    }

    fn scrub(&mut self, ui: &Ui, span: Span, total: usize) -> Option<usize> {
        let r = span.bounds;
        let response = ui.interact(r, ui.scope_id().with("waveform"), Sense::click_and_drag());
        let hover = response.hover_pos();
        if let Some(point) = hover {
            let delta = ui.input(|i| i.smooth_scroll_delta());
            if delta.y.abs() > 0.01 {
                self.nav.time.zoom(
                    (point.x - r.left()) / r.width(),
                    (-delta.y * 0.004).exp(),
                    512. / total as f32,
                );
            }
            if delta.x.abs() > 0.01 {
                self.nav.time.pan(-delta.x / r.width());
            }
        }
        if response.drag_started()
            && !ui.input(|i| i.modifiers.shift)
            && let Some(pos) = ui.input(|i| i.pointer.press_origin())
        {
            self.pause();
            let start = span.at(pos.x);
            self.nav.drag = Some((start, start));
        }
        if response.dragged() || response.drag_stopped() {
            if let Some((_, end)) = &mut self.nav.drag {
                if let Some(p) = response.interact_pointer_pos() {
                    *end = span.at(p.x);
                }
            } else {
                self.nav.time.pan(-response.drag_delta().x / r.width());
            }
        }
        if response.drag_stopped()
            && let Some((a, b)) = self.nav.drag.take()
        {
            if a != b {
                self.select(a.min(b)..a.max(b));
            }
        } else if response.double_clicked() {
            self.clear_region();
            self.nav.time = Zoom::default();
        } else if response.clicked()
            && let Some(point) = hover
        {
            self.seek(span.at(point.x).min(total - 1));
        }
        response.on_hover_cursor(if ui.input(|i| i.modifiers.shift) {
            CursorIcon::Grab
        } else {
            CursorIcon::Crosshair
        });
        hover.map(|p| span.at(p.x))
    }

    fn transport(&mut self, ui: &mut Ui, r: Rect, data: &Data) {
        let Data::File(doc) = data else {
            return;
        };
        let format = doc.asset.clip.format();
        let total = doc.asset.clip.frames().len();
        let selected = doc.selected.is_some();
        let range = doc.reading().region.clone();
        let narrow = r.width() < 920.;
        let y = r.center().y;
        let mut x = r.left();
        let mut ctrl = |name: &str, symbol: Icon, width: f32, tone: Tone, id: &str| {
            let h = if tone == Tone::Primary { 32. } else { 29. };
            let clicked = Button::new(name)
                .icon(symbol)
                .compact(true)
                .tone(tone)
                .show(ui, rect(x, y - h * 0.5, width, h), id)
                .clicked();
            x += width + 5.;
            clicked
        };
        if ctrl(
            "先頭に戻る  Home",
            Icon::SkipBack,
            28.,
            Tone::Bare,
            "rewind",
        ) {
            self.seek(range.start);
        }
        let playing = self.audition.is_some();
        let (name, glyph) = if playing {
            ("一時停止  Space", Icon::Pause)
        } else {
            ("再生  Space", Icon::Play)
        };
        if ctrl(name, glyph, 39., Tone::Primary, "play") {
            self.toggle_play();
        }
        if ctrl(
            "繰り返し再生  L",
            Icon::Repeat2,
            31.,
            if self.repeat {
                Tone::Active
            } else {
                Tone::Bare
            },
            "repeat",
        ) {
            self.toggle_repeat();
        }
        let p = ui.painter();
        x += 9.;
        let now = time(format.seconds(self.nav.cursor));
        let len = time(doc.asset.clip.duration());
        let clock = rect(x - 5., y - 15., 194., 30.);
        let edit = ui.interact(clock, ui.scope_id().with("timecode"), Sense::click());
        edit.widget_info(|| {
            WidgetInfo::labeled(
                egui::Role::Button,
                true,
                format!("再生位置 {now} / {len}　区間を指定"),
            )
        });
        if edit.hovered() {
            p.rect_filled(clock, 5., FIELD);
        }
        if edit.has_focus() {
            border(p, clock, 5., MINT);
        }
        if edit
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("時間・フレーム番号で区間を指定  T")
            .clicked()
        {
            self.edit_region();
        }
        p.text(pos2(x, y), Align2::LEFT_CENTER, now, number(15.), MAIN);
        p.text(
            pos2(x + 89., y),
            Align2::LEFT_CENTER,
            format!("/  {len}"),
            mono(13.),
            MUTED,
        );
        x += if narrow { 198. } else { 212. };
        line(p, pos2(x, y - 10.), pos2(x, y + 10.), LINE);
        x += 12.;
        let gain_before = self.gain;
        if Button::new("ミュート切替")
            .compact(true)
            .icon(if self.gain > 0. {
                Icon::Volume2
            } else {
                Icon::VolumeX
            })
            .show(ui, rect(x, y - 15., 30., 30.), "mute")
            .clicked()
        {
            if self.gain > 0. {
                self.last_gain = self.gain;
                self.gain = 0.;
            } else {
                self.gain = self.last_gain;
            }
        }
        x += 34.;
        let slider = rect(x, y - 12., if narrow { 68. } else { 90. }, 24.);
        let vol = ui.interact(
            slider,
            ui.scope_id().with("volume"),
            Sense::click_and_drag(),
        );
        vol.widget_info(|| WidgetInfo::slider(true, f64::from(self.gain), "試聴音量"));
        if (vol.dragged() || vol.clicked())
            && let Some(pos) = vol.interact_pointer_pos()
        {
            self.gain = ((pos.x - slider.left()) / slider.width()).clamp(0., 1.);
        }
        if vol.has_focus() {
            let step = ui.input(|i| {
                i.key_pressed(egui::Key::ArrowUp) as i8 - i.key_pressed(egui::Key::ArrowDown) as i8
            });
            self.gain = (self.gain + f32::from(step) * 0.05).clamp(0., 1.);
            border(p, slider.expand(2.), 4., MINT);
        }
        if self.gain != gain_before
            && let Some(a) = &self.audition
        {
            a.set_gain(self.gain);
        }
        let knob = x + slider.width() * self.gain;
        p.rect_filled(rect(x, y - 1.5, slider.width(), 3.), 2., LINE);
        p.rect_filled(rect(x, y - 1.5, knob - x, 3.), 2., MINT);
        p.circle_filled(pos2(knob, y), 4.5, MAIN);
        let level = if self.gain == 0. {
            "Mute".into()
        } else {
            format!("{:.1} dB", 20. * self.gain.log10())
        };
        vol.on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!("試聴音量　{level}　測定には影響しません"));
        x = slider.right() + 21.;
        let mut right = r.right();
        for (name, symbol, factor) in [
            ("時間軸を拡大", Icon::ZoomIn, 0.5),
            ("時間軸を縮小", Icon::ZoomOut, 2.),
            ("選択区間を画面に合わせる", Icon::Scan, 0.),
        ] {
            right -= 34.;
            if Button::new(name)
                .icon(symbol)
                .compact(true)
                .disabled(factor > 1. && self.nav.time.span >= 1.)
                .show(ui, rect(right, y - 15., 31., 30.), name)
                .clicked()
            {
                if factor == 0. {
                    self.nav.fit(range.clone(), total);
                } else {
                    let anchor = self.nav.time.unit(self.nav.cursor as f32 / total as f32);
                    self.nav.time.zoom(
                        if (0.05..0.95).contains(&anchor) {
                            anchor
                        } else {
                            0.5
                        },
                        factor,
                        512. / total as f32,
                    );
                }
            }
        }
        right -= 34.;
        if Button::new("区間を数値で指定  T")
            .icon(Icon::Timer)
            .compact(true)
            .show(ui, rect(right, y - 15., 31., 30.), "range-dialog")
            .clicked()
        {
            self.edit_region();
        }
        right -= 14.;
        if selected {
            let w = if narrow { 32. } else { 103. };
            right -= w;
            if Button::new("選択解除")
                .icon(Icon::X)
                .tone(Tone::Active)
                .compact(narrow)
                .show(ui, rect(right, y - 14., w, 28.), "deselect")
                .clicked()
            {
                self.clear_region();
            }
            right -= 12.;
        }
        let message = if let Some((a, b)) = self.nav.drag {
            format!("選択  {}", time(format.seconds(a.abs_diff(b))))
        } else if selected {
            if right - x >= 210. {
                format!(
                    "{}  –  {}",
                    time(format.seconds(range.start)),
                    time(format.seconds(range.end))
                )
            } else {
                format!("選択  {}", time(format.seconds(range.len())))
            }
        } else if right - x > 288. {
            "波形をドラッグして区間を解析  ·  ホイールで拡大".into()
        } else {
            "ドラッグで区間を解析".into()
        };
        if right - x > 112. {
            let color = if selected || self.nav.drag.is_some() {
                MINT
            } else {
                MUTED
            };
            p.text(
                pos2(right, y),
                Align2::RIGHT_CENTER,
                message,
                if selected || self.nav.drag.is_some() {
                    mono(12.)
                } else {
                    font(12.)
                },
                color,
            );
        }
    }
}

fn axes(p: &Painter, span: Span, format: Format) {
    let r = span.bounds;
    let start = format.seconds(span.first);
    let end = format.seconds(span.end());
    let step = f64::from(nice_step((end - start) as f32 / (r.width() / 94.)).max(0.001));
    let first = (start / step).ceil();
    for i in 0..64 {
        let seconds = (first + f64::from(i)) * step;
        if seconds > end + 1e-8 {
            break;
        }
        let x = r.left() + r.width() * ((seconds - start) / (end - start)) as f32;
        let label = time(seconds);
        let label = if step >= 1. {
            &label[..label.len() - 4]
        } else {
            &label
        };
        let pad = label.len() as f32 * 3.4;
        line(p, pos2(x, r.top()), pos2(x, r.bottom()), GRID);
        p.text(
            pos2(x.clamp(r.left() + pad, r.right() - pad), r.bottom() + 12.),
            Align2::CENTER_CENTER,
            label,
            mono(11.),
            MUTED,
        );
    }
}

fn waveform(p: &Painter, span: Span, data: &Data) {
    let bounds = span.bounds;
    let p = p.with_clip_rect(bounds);
    let format = data.reading().spectrum.format;
    let tracks = format.channels();
    let height = bounds.height() / tracks as f32;
    let density = p.pixels_per_point();
    let width = (density * bounds.width()).ceil() as usize;
    let centers = [bounds.top() + height / 2., bounds.top() + 1.5 * height];
    for &center in &centers[..tracks] {
        line(
            &p,
            pos2(bounds.left(), center),
            pos2(bounds.right(), center),
            LINE,
        );
    }
    let scale = 0.46 * height;
    for i in 0..width {
        let env = match data {
            Data::File(doc) => {
                let start = span.first + (i as u64 * span.len as u64 / width as u64) as usize;
                let end = span.first + ((i + 1) as u64 * span.len as u64 / width as u64) as usize;
                doc.asset
                    .overview
                    .envelope(doc.asset.clip.frames(), start, end.max(start + 1))
            }
            Data::Live(live) => {
                let len = live.waveform.len();
                let mut value = Envelope::default();
                let a = i * len / width;
                let b = ((i + 1) * len).div_ceil(width);
                for &env in &live.waveform[a..b] {
                    value.include(env);
                }
                value
            }
        };
        let x = bounds.left() + i as f32 / density;
        for c in 0..tracks {
            let y = centers[c];
            let top = y - scale * env.max[c].clamp(-1., 1.);
            let bot = y - scale * env.min[c].clamp(-1., 1.);
            let color = if env.max[c] >= 1. || env.min[c] <= -1. {
                RED
            } else {
                PAIR[c]
            };
            if top != bot {
                p.rect_filled(
                    rect(x, top, 1. / density, (bot - top).max(0.8)),
                    0.,
                    color.gamma_multiply(0.82),
                );
            }
        }
    }
}

fn highlight(p: &Painter, span: Span, selection: Range<usize>) {
    let r = span.bounds;
    let a = span.x(selection.start).clamp(r.left(), r.right());
    let b = span.x(selection.end).clamp(r.left(), r.right());
    let veil = Color::from_black_alpha(120);
    p.rect_filled(rect(r.left(), r.top(), a - r.left(), r.height()), 0., veil);
    p.rect_filled(rect(b, r.top(), r.right() - b, r.height()), 0., veil);
    if b > a {
        let selected = rect(a, r.top(), b - a, r.height());
        p.rect_filled(selected, 0., MINT.gamma_multiply(0.11));
        border(p, selected, 1., MINT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overlapping_marks_merge_for_display_only() {
        let span = Span::new(rect(0., 0., 1000., 100.), 0..80000, Zoom::default());
        let events: Vec<_> = (0..80000)
            .step_by(2)
            .map(|start| Finding {
                kind: Kind::FullScale,
                start,
                end: start + 1,
            })
            .collect();
        let bars = span.marks(&events, Kind::FullScale);
        assert_eq!(bars.len(), 1);
        assert_eq!(bars[0], 0.0..1000.0);
        assert_eq!(events.len(), 40000);
        assert!(span.marks(&events, Kind::Quiet).is_empty());
        let zoomed = Span::new(span.bounds, 200..400, Zoom::default());
        assert_eq!(zoomed.marks(&events, Kind::FullScale).len(), 100);
    }
    #[test]
    fn right_edge_is_exclusive_and_round_trips_inside_zoom() {
        let bounds = rect(22., 15., 1000., 100.);
        let span = Span::new(
            bounds,
            10..100010,
            Zoom {
                start: 0.25,
                span: 0.5,
            },
        );
        assert_eq!(span.at(bounds.right()), 75010);
        assert_eq!(span.at(1.), 25010);
        assert_eq!(span.at(span.x(45220)), 45220);
    }
}
