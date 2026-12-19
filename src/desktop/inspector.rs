//! A persistent meter rail. In live and audition modes the horizontal meters
//! use the last ~100 ms; the integrated row retains its own measurement span.

use super::{Data, Dialog, Studio, View, style::*};
use audio_analyzer::{
    Frame,
    analysis::{Kind, Levels},
};
use eframe::egui::{
    Align2, Color32 as Color, CursorIcon, Painter, Rect, Role, Sense, Ui, WidgetInfo, pos2, vec2,
};
use lucide_icons::Icon;

pub(super) fn event_label(kind: Kind) -> (&'static str, Color, Icon) {
    match kind {
        Kind::FullScale => ("フルスケール", RED, Icon::TriangleAlert),
        Kind::Cancellation => ("モノ合成で減衰", AMBER, Icon::Waves),
        Kind::Quiet => ("無音に近い区間", LILAC, Icon::VolumeX),
    }
}

fn local(samples: &[Frame], channel: usize) -> (f32, f32) {
    let mut peak = 0f32;
    let mut energy = 0f64;
    for sample in samples {
        energy += f64::from(sample[channel]).powi(2);
        peak = peak.max(sample[channel].abs());
    }
    (
        20. * peak.max(1e-8).log10(),
        (10. * (energy / samples.len().max(1) as f64).max(1e-16).log10()) as f32,
    )
}

fn meter(p: &Painter, r: Rect, peak: f32, rms: f32, c: Color) {
    let width = |db: f32| ((db + 60.) / 60.).clamp(0., 1.) * r.width();
    let peak_x = r.left() + width(peak);
    let rms_x = r.left() + width(rms);
    p.rect_filled(r, 2., BG);
    let cells = (r.width() / 4.).round().max(1.) as usize;
    let step = r.width() / cells as f32;
    for i in 0..cells {
        let t = (i as f32 + 0.5) / cells as f32;
        let x = r.left() + i as f32 * step;
        let color = if t > 0.966 {
            RED
        } else if t > 0.9 {
            AMBER
        } else {
            c
        };
        let color = if x < rms_x {
            color
        } else if x < peak_x {
            color.gamma_multiply(0.48)
        } else {
            LINE
        };
        p.rect_filled(rect(x, r.top(), step - 1., r.height()), 0.8, color);
    }
    if peak > -60. {
        p.rect_filled(
            rect(peak_x - 1., r.top() - 2., 2., r.height() + 4.),
            1.,
            if peak >= 0. { RED } else { MAIN },
        );
    }
}

fn label(p: &Painter, area: Rect, name: &str, value: &str, c: Color) {
    let x = area.left();
    p.text(
        pos2(x, area.center().y),
        Align2::LEFT_CENTER,
        name,
        font(12.),
        MUTED,
    );
    p.text(
        area.right_center(),
        Align2::RIGHT_CENTER,
        value,
        mono(13.),
        c,
    );
}

fn levels(ui: &Ui, r: Rect, values: &Levels, window: Option<&[Frame]>, stale: bool) {
    let p = ui.painter();
    let wide = r.height() > 123.;
    let y = r.top() + if wide { 24. } else { 18. };
    p.text(
        pos2(r.left(), y),
        Align2::LEFT_CENTER,
        if window.is_some() {
            "現在のレベル"
        } else {
            "ピーク / RMS"
        },
        bold(14.),
        MAIN,
    );
    p.text(
        pos2(r.right(), y),
        Align2::RIGHT_CENTER,
        "dBFS",
        mono(11.),
        MUTED,
    );
    let left = r.left() + 20.;
    let width = r.width() - 75.;
    for (i, &c) in PAIR.iter().enumerate() {
        let y = y + if wide { 32. } else { 25. } + i as f32 * if wide { 26. } else { 22. };
        let (peak, rms) = if stale {
            (-160., -160.)
        } else if let Some(ch) = values.channels.get(i) {
            if let Some(samples) = window {
                local(samples, i)
            } else {
                (ch.peak_dbfs, ch.rms_dbfs)
            }
        } else {
            (-160., -160.)
        };
        let name = if values.channels.len() == 1 {
            ["M", "–"][i]
        } else {
            ["L", "R"][i]
        };
        let value = if values.channels.len() <= i || stale {
            "—".into()
        } else {
            db(peak)
        };
        p.text(pos2(r.left(), y), Align2::LEFT_CENTER, name, number(13.), c);
        meter(p, rect(left, y - 5., width, 10.), peak, rms, c);
        p.text(
            pos2(r.right(), y),
            Align2::RIGHT_CENTER,
            &value,
            mono(13.),
            if peak >= 0. { RED } else { TEXT },
        );
        let response = ui.interact(
            rect(r.left(), y - 10., r.width(), 20.),
            ui.scope_id().with(("level", i)),
            Sense::hover(),
        );
        let info = format!("{name}    Peak  {value} dBFS    RMS  {} dBFS", db(rms));
        response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &info));
        response.on_hover_text(info);
    }
    let y = y + if wide { 82. } else { 67. };
    for tick in [-60, -36, -18, -6, 0] {
        if width < 155. && tick == -6 {
            continue;
        }
        p.text(
            pos2(left + (60 + tick) as f32 / 60. * width, y),
            Align2::CENTER_CENTER,
            tick.to_string(),
            mono(10.),
            MUTED,
        );
    }
}

impl Studio {
    pub(super) fn inspector(&mut self, ui: &Ui, outer: Rect, data: &Data) {
        let p = ui.painter();
        let doc = data.reading();
        let v = &doc.levels;
        let compact = outer.height() < 506.;
        let small = outer.height() < 431.;
        let pad = if outer.width() < 260. { 15. } else { 21. };
        let inner = outer.shrink2(vec2(pad, 0.));
        let (x, w) = (inner.left(), inner.width());
        let mut y = inner.top();
        let mut block = |height: f32| {
            let r = rect(x, y, w, height);
            y += height;
            line(p, r.left_bottom(), r.right_bottom(), LINE);
            r
        };
        let level_box = block(if compact { 100. } else { 133. });
        let loud_box = block(if small {
            104.
        } else if compact {
            130.
        } else {
            153.
        });
        let phase_box = block(if small {
            65.
        } else if compact {
            79.
        } else {
            98.
        });
        let monitor = (data.live() || self.audition.is_some()).then(|| data.scope(self.nav.cursor));
        levels(ui, level_box, v, monitor, data.stale());

        let y = loud_box.top() + if compact { 16. } else { 23. };
        p.text(
            pos2(x, y),
            Align2::LEFT_CENTER,
            "ラウドネス",
            font(14.),
            MAIN,
        );
        let span = if data.live() {
            "入力開始から"
        } else if data.selected() {
            "選択区間"
        } else {
            "全体"
        };
        p.text(
            pos2(inner.right(), y),
            Align2::RIGHT_CENTER,
            span,
            font(11.5),
            MUTED,
        );
        let y = y + if compact { 34. } else { 40. };
        let value = optional(v.integrated_lufs);
        let big = p.text(
            pos2(x, y),
            Align2::LEFT_CENTER,
            &value,
            number(if compact { 28. } else { 34. }),
            MAIN,
        );
        p.text(
            pos2(big.right() + 8., y + 6.),
            Align2::LEFT_CENTER,
            "LUFS",
            bold(12.),
            MINT,
        );
        let response = ui.interact(
            loud_box,
            ui.scope_id().with("loudness-link"),
            Sense::click(),
        );
        response.widget_info(|| {
            WidgetInfo::labeled(
                Role::Button,
                true,
                format!("積分ラウドネス {value} LUFS、履歴を表示"),
            )
        });
        if response.clicked() {
            self.view = View::Loudness;
        }
        if response.has_focus() {
            border(p, loud_box, 5., MINT);
        }
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text("Integrated LUFS  ·  クリックで時間変化を表示");
        if let Some(delta) = self
            .baseline
            .as_ref()
            .filter(|b| b.visible)
            .and_then(|base| base.trace.integrated)
            .zip(v.integrated_lufs)
            .map(|(a, b)| b - a)
            && w > 223.
        {
            p.text(
                pos2(inner.right(), y + 5.),
                Align2::RIGHT_CENTER,
                format!("{delta:+.1} LU"),
                mono(11.5),
                AMBER,
            );
        }

        let peak = v.true_peak();
        let delta = if small { 18. } else { 21. };
        let base = loud_box.bottom() - if small { 32. } else { 56. };
        label(
            p,
            rect(x, base, w, delta),
            "True Peak",
            &format!("{} dBTP", db(peak)),
            if peak > 0. {
                RED
            } else if peak > -1. {
                AMBER
            } else {
                TEXT
            },
        );
        if !small {
            label(
                p,
                rect(x, base + delta + 2., w, delta),
                "Range",
                &format!("{} LU", optional(v.range_lu)),
                TEXT,
            );
        }

        let y = phase_box.top() + if compact { 17. } else { 21. };
        let corr = v.correlation;
        let color = if corr.is_some_and(|v| v < 0.) {
            AMBER
        } else {
            MINT
        };
        p.text(pos2(x, y), Align2::LEFT_CENTER, "位相相関", font(14.), MAIN);
        p.text(
            pos2(inner.right(), y),
            Align2::RIGHT_CENTER,
            corr.map_or("—".into(), |v| format!("{v:+.2}")),
            number(15.),
            color,
        );
        let bar = rect(x, y + 17., w, 5.);
        p.rect_filled(bar, 3., LINE);
        let cx = bar.center().x;
        if let Some(c) = corr {
            let end = cx + bar.width() * 0.5 * c;
            p.rect_filled(
                rect(cx.min(end), bar.top(), (end - cx).abs(), bar.height()),
                2.,
                color,
            );
            p.circle_filled(pos2(end, bar.center().y), 4., color);
        }
        line(
            p,
            pos2(cx, bar.top() - 3.),
            pos2(cx, bar.bottom() + 3.),
            TEXT,
        );
        let legend = bar.bottom() + if small { 12. } else { 16. };
        for (xx, anchor, text) in [
            (x, Align2::LEFT_CENTER, "−1"),
            (cx, Align2::CENTER_CENTER, "0"),
            (inner.right(), Align2::RIGHT_CENTER, "+1"),
        ] {
            p.text(pos2(xx, legend), anchor, text, mono(11.), MUTED);
        }
        let phase = ui.interact(phase_box, ui.scope_id().with("phase-link"), Sense::click());
        phase.widget_info(|| WidgetInfo::labeled(Role::Button, true, "ステレオ表示"));
        if phase.clicked() {
            self.view = View::Stereo;
        }
        if phase.has_focus() {
            border(p, phase_box, 4., MINT);
        }
        let mix = v
            .mono_change_db
            .map_or("モノラルまたは信号なし".into(), |d| {
                format!("モノに合成したときの変化  {d:.2} dB")
            });
        phase
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(mix);

        let bottom = outer.bottom() - if small { 8. } else { 15. };
        let check = rect(x, bottom - 36., w, 36.);
        let peaks = rect(
            x,
            phase_box.bottom(),
            w,
            check.top() - phase_box.bottom() - 6.,
        );
        if peaks.height() >= 53. {
            let title = peaks.top() + 18.;
            p.text(
                pos2(x, title),
                Align2::LEFT_CENTER,
                "周波数ピーク",
                font(13.5),
                TEXT,
            );
            p.text(
                pos2(inner.right(), title),
                Align2::RIGHT_CENTER,
                "dBFS",
                mono(11.),
                MUTED,
            );
            let rows = ((peaks.height() - 30.) / 24.).floor().clamp(1., 6.) as usize;
            for (i, peak) in doc.peaks.iter().take(rows).enumerate() {
                let r = rect(x, peaks.top() + 30. + i as f32 * 24., w, 24.);
                let c = PAIR[peak.channel - 1];
                let action = ui.interact(r, ui.scope_id().with(("peak", i)), Sense::click());
                let name = frequency(peak.hz);
                action.widget_info(|| {
                    WidgetInfo::labeled(Role::Button, true, format!("{name} を固定"))
                });
                if action.hovered() || action.has_focus() {
                    p.rect_filled(r, 4., FIELD);
                }
                p.circle_filled(pos2(x + 4., r.center().y), 2.6, c);
                p.text(
                    r.left_center() + vec2(14., 0.),
                    Align2::LEFT_CENTER,
                    &name,
                    mono(12.),
                    MAIN,
                );
                if w > 214. {
                    p.text(
                        r.left_center() + vec2(115., 0.),
                        Align2::LEFT_CENTER,
                        note(peak.hz).split_whitespace().next().unwrap_or(""),
                        mono(11.5),
                        MUTED,
                    );
                }
                p.text(
                    r.right_center(),
                    Align2::RIGHT_CENTER,
                    format!("{:.1}", peak.dbfs),
                    mono(12.),
                    TEXT,
                );
                if action.clicked() {
                    self.nav.fixed_hz = Some(peak.hz);
                    self.nav.freq = Default::default();
                    self.view = View::Spectrum;
                }
                action
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("周波数を固定");
            }
            if doc.peaks.is_empty() {
                p.text(
                    pos2(x, title + 25.),
                    Align2::LEFT_CENTER,
                    "検出なし",
                    font(12.),
                    MUTED,
                );
            }
        }
        if let Data::Live(live) = data {
            let (text, c) = if data.stale() {
                ("入力待ち".into(), AMBER)
            } else if live.interruptions > 0 || live.lost_frames > 0 {
                (
                    format!(
                        "中断 {} 回・欠落 {} フレーム",
                        live.interruptions, live.lost_frames
                    ),
                    RED,
                )
            } else {
                ("受信中  ·  欠落なし".into(), MINT)
            };
            elide(p, check, &text, font(13.), c);
        } else {
            let count = doc.findings.len();
            let (text, symbol, tone) = if count > 0 {
                (
                    format!("検出箇所　{count} 件"),
                    Icon::TriangleAlert,
                    Tone::Danger,
                )
            } else {
                ("信号チェック".into(), Icon::CircleCheck, Tone::Field)
            };
            if Button::new(&text)
                .icon(symbol)
                .tone(tone)
                .tip("フルスケール・モノ合成時の減衰・無音に近い区間")
                .show(ui, check, "checks")
                .clicked()
            {
                self.check_all = false;
                self.dialog = Some(Dialog::Findings);
            }
        }
    }
}
