use super::*;
use eframe::egui::Shape;
use lucide_icons::Icon;

fn compensate(phase: f32, hz: f32, ms: f32) -> f32 {
    (phase + hz * ms * 0.36 + 180.).rem_euclid(360.) - 180.
}

fn draw_curve(
    p: &Painter,
    r: Rect,
    points: impl Iterator<Item = Option<Pos2>>,
    color: Color,
    wrap: bool,
) {
    let p = p.with_clip_rect(r.expand(1.));
    let mut part = Vec::<Pos2>::new();
    let flush = |part: &mut Vec<Pos2>| {
        if part.len() >= 2 {
            p.add(Shape::line(std::mem::take(part), Stroke::new(1.4, color)));
        } else if let Some(pt) = part.pop() {
            p.circle_filled(pt, 1.2, color);
        }
    };
    for point in points {
        if let Some(pt) = point {
            if wrap
                && part
                    .last()
                    .is_some_and(|last| (last.y - pt.y).abs() > r.height() * 0.5)
            {
                flush(&mut part);
            }
            part.push(pt);
        } else {
            flush(&mut part);
        }
    }
    flush(&mut part);
}

impl Studio {
    pub(super) fn response(&mut self, ui: &Ui, bounds: Rect, data: &Data) {
        let doc = data.reading();
        let spec = &doc.spectrum;
        let p = ui.painter();
        let n = spec.windows;
        let missing = if !spec.format.stereo() {
            Some("同じ機器の2チャンネル、またはステレオ音源が必要です")
        } else if n < 3 {
            Some("平均に必要な窓が足りません。範囲を広げるか FFT を小さくしてください")
        } else if !spec.bins.iter().any(|bin| bin.transfer.is_some()) {
            Some("両方のチャンネルに信号が必要です")
        } else {
            None
        };
        if let Some(msg) = missing {
            icon(p, bounds.center() - vec2(0., 55.), Icon::Cable, 32., MINT);
            p.text(
                bounds.center() - vec2(0., 10.),
                Align2::CENTER_CENTER,
                msg,
                font(13.),
                MAIN,
            );
            if !data.live()
                && Button::new("測定デモを開く")
                    .tone(Tone::Field)
                    .show(
                        ui,
                        Rect::from_center_size(bounds.center() + vec2(0., 41.), vec2(158., 36.)),
                        "response-demo",
                    )
                    .clicked()
            {
                self.analyze(super::super::Request::Demo(
                    audio_analyzer::demo::Demo::Response,
                ));
            }
            return;
        }
        let small = bounds.height() < 365.;
        let strip = rect(
            bounds.left() + 21.,
            bounds.top() + 2.,
            bounds.width() - 42.,
            34.,
        );
        let lag = doc.alignment.map(|a| a.lag_ms);
        let measured = if let Some(a) = doc.alignment {
            format!("R − L   {:+.3} ms  /  {:+} samples", a.lag_ms, a.lag_frames)
        } else {
            "R − L   遅延を特定できません".into()
        };
        p.text(
            strip.left_center(),
            Align2::LEFT_CENTER,
            measured,
            mono(if strip.width() < 555. { 11.5 } else { 13. }),
            TEXT,
        );
        let compensate_on = self.chart.phase_align && lag.is_some();
        if Button::new(if compensate_on {
            "遅延補正中"
        } else {
            "位相の遅延補正"
        })
        .disabled(lag.is_none())
        .tone(if compensate_on {
            Tone::Active
        } else {
            Tone::Field
        })
        .tip("位相表示から推定遅延を引きます。書き出しは補正前の値です")
        .show(
            ui,
            rect(strip.right() - 135., strip.top() + 2., 135., 29.),
            "align",
        )
        .clicked()
        {
            self.chart.phase_align = !self.chart.phase_align;
        }
        let offset = if compensate_on {
            lag.unwrap_or_default()
        } else {
            0.
        };
        let y = strip.bottom() + 14.;
        let gap = if small { 16. } else { 29. };
        let area = rect(
            bounds.left() + 61.,
            y,
            bounds.width() - 89.,
            bounds.bottom() - y - if small { 33. } else { 53. },
        );
        let scale = (area.height() - 2. * gap) / 3.;
        let cursor = probe(ui, area, spec.format, &mut self.nav);
        let axis = Axis::new(area, spec.format, self.nav.freq);
        for (i, (a, b, step, unit, c)) in [
            (-24., 24., 24., "dB", MINT),
            (-180., 180., 180., "°", LILAC),
            (0., 1., 0.5, "γ²", AMBER),
        ]
        .into_iter()
        .enumerate()
        {
            let r = rect(
                area.left(),
                y + i as f32 * (scale + gap),
                area.width(),
                scale,
            );
            let row = Axis { bounds: r, ..axis };
            p.rect_filled(r, 4., PLOT);
            y_grid(p, r, a, b, step);
            row.grid(p, i == 2);
            p.text(
                pos2(bounds.left() + 11., r.center().y),
                Align2::LEFT_CENTER,
                unit,
                mono(11.),
                c,
            );
            let points = spec.bins.iter().enumerate().skip(1).map(|(k, bin)| {
                let t = bin.transfer?;
                if t.coherence < self.chart.threshold && i != 2 {
                    return None;
                }
                let hz = k as f32 * spec.bin_hz();
                let x = axis.x(hz);
                if x < r.left() - 3. || x > r.right() + 3. {
                    return None;
                }
                let value = match i {
                    0 => t.gain_db,
                    1 => compensate(t.phase_deg, hz, offset),
                    _ => t.coherence,
                };
                Some(pos2(x, y_at(r, value, a, b)))
            });
            draw_curve(p, r, points, c, i == 1);
            if i == 2 {
                let y = y_at(r, self.chart.threshold, 0., 1.);
                line(
                    p,
                    pos2(r.left(), y),
                    pos2(r.right(), y),
                    AMBER.gamma_multiply(0.45),
                );
            }
        }
        if let Some(hz) = cursor {
            let x = axis.x(hz);
            guide(p, area, x);
            let bin_hz = (hz / spec.bin_hz()).round() * spec.bin_hz();
            let resolved = hz >= spec.bin_hz();
            let mut rows = vec![(frequency(if resolved { bin_hz } else { hz }), MAIN)];
            if !resolved {
                rows.push(("FFT 分解能未満".into(), MUTED));
            } else if let Some(t) = spec.at(hz).and_then(|b| b.transfer) {
                if t.coherence >= self.chart.threshold {
                    rows.push((format!("H1   {:+.2} dB", t.gain_db), MINT));
                    rows.push((
                        format!("φ    {:+.1}°", compensate(t.phase_deg, bin_hz, offset)),
                        LILAC,
                    ));
                } else {
                    rows.push(("コヒーレンス不足".into(), RED));
                }
                rows.push((format!("γ²    {:.3}", t.coherence), AMBER));
            } else {
                rows.push(("信号不足".into(), MUTED));
            }
            tip(p, area, pos2(x, area.top() + 5.), &rows);
        }
        if !small {
            p.text(
                pos2(area.left(), bounds.bottom() - 14.),
                Align2::LEFT_CENTER,
                format!(
                    "L = Reference    R = Measurement     ·     γ² ≥ {:.2} の帯域を表示",
                    self.chart.threshold
                ),
                font(12.),
                MUTED,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn positive_lag_removes_negative_phase() {
        assert!(compensate(-90., 1000., 3.25).abs() < 0.001);
        assert_eq!(compensate(90., 1000., 0.), 90.);
    }
}
