use super::*;
use eframe::egui::Shape;

/// Bound line tessellation for long files while retaining both extrema
/// and their temporal order in every physical pixel column.
fn envelope(points: &[Pos2], density: f32) -> Vec<Pos2> {
    let mut path = Vec::new();
    let column = |point: &Pos2| (point.x * density).floor();
    for span in points.chunk_by(|a, b| column(a) == column(b)) {
        if span.len() <= 4 {
            path.extend_from_slice(span);
            continue;
        }
        let (mut low, mut high) = (0, 0);
        for (i, point) in span.iter().enumerate().skip(1) {
            if point.y < span[low].y {
                low = i;
            }
            if point.y > span[high].y {
                high = i;
            }
        }
        let mut last = None;
        for i in [0, low.min(high), low.max(high), span.len() - 1] {
            if last != Some(i) {
                path.push(span[i]);
                last = Some(i);
            }
        }
    }
    path
}

fn segment(p: &Painter, points: &mut Vec<Pos2>, color: Color) {
    if points.len() > 1 {
        let path = if points.len() as f32 > p.clip_rect().width() * p.pixels_per_point() * 4. {
            let path = envelope(points, p.pixels_per_point());
            points.clear();
            path
        } else {
            std::mem::take(points)
        };
        p.add(Shape::line(path, Stroke::new(1.8, color)));
    } else if let Some(point) = points.pop() {
        p.circle_filled(point, 3., color);
    }
}

impl Studio {
    pub(super) fn loudness(&mut self, ui: &Ui, bounds: Rect, data: &Data) {
        let reading = data.reading();
        let p = ui.painter();
        let format = reading.spectrum.format;
        let r = rect(
            bounds.left() + 54.,
            bounds.top() + 20.,
            bounds.width() - 80.,
            bounds.height() - 90.,
        );
        let left = reading.region.start;
        let length = reading.region.len().max(1) as f32;
        let x = |frame: usize| r.left() + r.width() * frame.saturating_sub(left) as f32 / length;
        let y = |val: f32| y_at(r, val, -60., 0.);
        p.rect_filled(r, 4., PLOT);
        y_grid(p, r, -60., 0., if r.height() > 240. { 6. } else { 12. });
        p.text(
            pos2(r.left() - 9., r.top() - 16.),
            Align2::RIGHT_CENTER,
            "LUFS",
            mono(10.),
            MUTED,
        );
        times(p, r, reading);
        let clip = p.with_clip_rect(r.expand(1.));
        for (index, c) in PAIR.into_iter().enumerate() {
            let mut points = Vec::new();
            for point in &reading.history {
                let level = if index == 0 {
                    point.momentary
                } else {
                    point.short
                };
                if let Some(v) = level {
                    points.push(pos2(x(point.end), y(v)));
                } else if !points.is_empty() {
                    segment(&clip, &mut points, c);
                }
            }
            segment(&clip, &mut points, c);
        }
        if let Some(lufs) = reading.levels.integrated_lufs {
            let py = y(lufs).clamp(r.top(), r.bottom());
            clip.add(Shape::dashed_line(
                &[pos2(r.left(), py), pos2(r.right(), py)],
                Stroke::new(1.2, AMBER),
                6.,
                5.,
            ));
            let label = format!("I  {lufs:.1} LUFS");
            let badge = rect(r.right() - 117., (py - 25.).max(r.top() + 1.), 114., 22.);
            clip.rect_filled(badge, 4., FIELD);
            clip.text(
                badge.center(),
                Align2::CENTER_CENTER,
                label,
                mono(12.),
                AMBER,
            );
        } else {
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                if reading.region.len() < ((format.rate() as usize + 5) / 10) * 4 {
                    "積分値の算出には 400 ms 以上の信号が必要です"
                } else {
                    "積分値の計算対象となる大きさの信号がありません"
                },
                font(13.),
                MUTED,
            );
        }
        let (hover, seek) = seek_plot(ui, r, reading, !data.live());
        if !data.live() && reading.region.contains(&self.nav.cursor) {
            guide(p, r, x(self.nav.cursor));
        }
        if let Some(at) = hover
            && !reading.history.is_empty()
        {
            let i = reading
                .history
                .partition_point(|level| x(level.end) <= at.x);
            let point = reading.history[i.saturating_sub(1)];
            guide(p, r, x(point.end));
            let rows = [
                (time(format.seconds(point.end)), MAIN),
                (format!("M    {} LUFS", optional(point.momentary)), MINT),
                (format!("S    {} LUFS", optional(point.short)), LILAC),
                (format!("Peak {} dBFS", db(point.peak)), TEXT),
            ];
            tip(p, r, at, &rows);
        }
        p.text(
            pos2(r.left(), bounds.bottom() - 20.),
            Align2::LEFT_CENTER,
            "M  400 ms    ·    S  3 s    ·    I  Integrated",
            font(12.5),
            MUTED,
        );
        p.text(
            pos2(r.right(), bounds.bottom() - 20.),
            Align2::RIGHT_CENTER,
            format!("LRA   {} LU", optional(reading.levels.range_lu)),
            mono(13.),
            TEXT,
        );
        if let Some(at) = seek {
            self.seek(at);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_envelope_retains_subpixel_peak_dip_and_temporal_order() {
        let mut points: Vec<_> = (0..10000).map(|i| pos2(i as f32 * 0.001, 0.)).collect();
        points[83].y = 2.;
        points[500].y = -6.;
        let collapsed = envelope(&points, 1.);
        assert!(collapsed.len() <= 40);
        assert_eq!(
            &collapsed[..4],
            &[points[0], points[83], points[500], points[999]]
        );
        assert!(collapsed.windows(2).all(|w| w[0].x < w[1].x));
        assert_eq!(collapsed.last(), points.last());
    }
}
