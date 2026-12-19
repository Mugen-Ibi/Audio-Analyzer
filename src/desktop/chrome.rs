//! Window layout and top-level controls. The chart and overview always get
//! a common timebase; the inspector occupies the space above the transport.

use super::{Data, Dialog, Studio, View, style::*};
use eframe::egui::{
    self, Align2, Color32 as Color, CursorIcon, Rect, Role, Sense, Stroke, Ui, WidgetInfo, pos2,
    vec2,
};
use lucide_icons::Icon;

use crate::brand::{MARK, rgba};
pub fn app_icon() -> egui::IconData {
    egui::IconData {
        rgba: rgba(128),
        width: 128,
        height: 128,
    }
}

#[derive(Debug, Clone, Copy)]
struct Layout {
    header: Rect,
    tabs: Rect,
    toolbar: Rect,
    chart: Rect,
    side: Rect,
    timeline: Rect,
}

impl Layout {
    fn fit(r: Rect) -> Self {
        let (x, y, w, h) = (r.left(), r.top(), r.width(), r.height());
        let small = h < 670.;
        let head = if small { 60. } else { 70. };
        let tabs = if small { 43. } else { 50. };
        let bar = if small { 39. } else { 44. };
        let rail = (w * 0.242).clamp(226., 330.).min(w * 0.32);
        let main = w - rail;
        let timeline = (h * 0.21).clamp(124., 206.);
        let bottom = r.bottom() - timeline;
        let top = y + head;
        Self {
            header: rect(x, y, w, head),
            tabs: rect(x, top, main, tabs),
            toolbar: rect(x, top + tabs, main, bar),
            chart: rect(x, top + tabs + bar, main, bottom - top - tabs - bar),
            side: rect(x + main, top, rail, bottom - top),
            timeline: rect(x, bottom, w, timeline),
        }
    }
}

impl Studio {
    pub(super) fn workspace(&mut self, ui: &mut Ui, data: Option<&Data>) {
        let r = ui.max_rect();
        let layout = Layout::fit(r);
        let p = ui.painter().clone();
        p.rect_filled(r, 0., BG);
        for panel in [layout.header, layout.side, layout.timeline] {
            p.rect_filled(panel, 0., PANEL);
        }
        line(
            &p,
            layout.header.left_bottom(),
            layout.header.right_bottom(),
            LINE,
        );
        line(
            &p,
            layout.tabs.left_bottom(),
            layout.tabs.right_bottom(),
            GRID,
        );
        line(&p, layout.side.left_top(), layout.side.left_bottom(), LINE);
        line(
            &p,
            layout.timeline.left_top(),
            layout.timeline.right_top(),
            LINE,
        );
        self.header(ui, layout.header, data);
        self.tabs(ui, layout.tabs);
        if let Some(data) = data {
            self.tools(ui, layout.toolbar, data);
            self.plot(ui, layout.chart, data);
            self.inspector(ui, layout.side, data);
            self.timeline(ui, layout.timeline, data);
        } else {
            let waiting = self.session.is_some() || self.job.is_some();
            icon(
                &p,
                r.center() - vec2(0., 60.),
                Icon::AudioWaveform,
                52.,
                MINT,
            );
            let label = if self.session.is_some() {
                "入力を待っています"
            } else if waiting {
                "音声を解析中"
            } else {
                "音声ファイルをドロップ"
            };
            p.text(r.center(), Align2::CENTER_CENTER, label, bold(21.), MAIN);
            p.text(
                r.center() + vec2(0., 34.),
                Align2::CENTER_CENTER,
                if self.session.is_some() {
                    "ループバックの場合は、対象の機器で音を再生してください"
                } else {
                    "WAV   FLAC   AIFF   MP3   M4A   Ogg   CAF"
                },
                font(14.),
                MUTED,
            );
            if self.session.is_some()
                && Button::new("接続をキャンセル")
                    .disabled(self.session.as_ref().is_some_and(super::Session::stopping))
                    .tone(Tone::Field)
                    .show(
                        ui,
                        Rect::from_center_size(r.center() + vec2(0., 84.), vec2(164., 36.)),
                        "cancel-connection",
                    )
                    .clicked()
            {
                self.stop_capture(super::Stop::Discard);
            }
        }
    }

    fn header(&mut self, ui: &Ui, r: Rect, data: Option<&Data>) {
        let p = ui.painter();
        let w = r.width();
        let y = r.center().y;
        let mut x = r.left() + if w >= 960. { 24. } else { 16. };
        for (i, (a, b)) in MARK.into_iter().enumerate() {
            let bx = x + 2. + i as f32 * 6.;
            let top = pos2(bx, y - 15. + a * 30.);
            let bottom = pos2(bx, y - 15. + b * 30.);
            p.line_segment([top, bottom], Stroke::new(3.7, MINT));
            for center in [top, bottom] {
                p.circle_filled(center, 1.85, MINT);
            }
        }
        p.text(
            pos2(x + 38., y - 1.),
            Align2::LEFT_CENTER,
            "Sonde",
            bold(25.),
            MAIN,
        );
        x += if w >= 960. { 139. } else { 128. };
        line(p, pos2(x, y - 16.), pos2(x, y + 16.), LINE);

        let live = self.session.is_some();
        let compact = w < 960.;
        let mut edge = r.right() - if compact { 12. } else { 20. };
        let mut next = |width: f32| {
            let button = rect(edge - width, y - 17., width, 34.);
            edge -= width + 9.;
            button
        };
        if Button::new("使い方とショートカット")
            .icon(Icon::CircleQuestionMark)
            .compact(true)
            .tip("操作ガイド  F1")
            .show(ui, next(32.), "help")
            .clicked()
        {
            self.dialog = Some(Dialog::Help);
        }
        if Button::new("書き出し")
            .icon(Icon::Download)
            .tone(Tone::Primary)
            .tip("解析レポート・CSV・画面画像  Ctrl+E")
            .disabled(
                live || self.document.is_none()
                    || self.export.is_some()
                    || self.request_png.is_some(),
            )
            .compact(compact)
            .show(ui, next(if compact { 38. } else { 111. }), "export")
            .clicked()
        {
            self.show_export();
        }
        if live {
            let stopping = self.session.as_ref().is_some_and(super::Session::stopping);
            if Button::new(if stopping {
                "停止中…"
            } else {
                "停止して解析"
            })
            .disabled(stopping)
            .icon(Icon::CircleStop)
            .tone(Tone::Danger)
            .show(ui, next(138.), "stop")
            .clicked()
            {
                self.stop_capture(super::Stop::Analyze);
            }
        } else if Button::new("ライブ入力")
            .icon(Icon::Radio)
            .tone(Tone::Field)
            .show(ui, next(119.), "inputs")
            .clicked()
        {
            self.open_inputs();
        }
        if Button::new("開く")
            .icon(Icon::FolderOpen)
            .tone(Tone::Field)
            .tip("音声ファイルを開く  Ctrl+O")
            .disabled(live)
            .show(ui, next(83.), "open")
            .clicked()
        {
            self.open_file();
        }

        x += if compact { 10. } else { 20. };
        let area = rect(x, y - 24., (edge - x - 6.).min(510.), 48.);
        let (name, kind, symbol) = if let Some(session) = &self.session {
            (
                session.endpoint.name.clone(),
                if data.is_some_and(Data::stale) {
                    "WAIT"
                } else {
                    "LIVE"
                },
                Icon::AudioLines,
            )
        } else if let Some(doc) = &self.document {
            (
                doc.asset.source.name(),
                doc.asset.source.kind(),
                match doc.asset.source {
                    super::model::Source::Demo(_) => Icon::Disc3,
                    super::model::Source::File(_) => Icon::FileAudio,
                    super::model::Source::Capture(_) => Icon::Mic,
                },
            )
        } else {
            ("デモを選ぶ".into(), "DEMO", Icon::Disc3)
        };
        let action = ui.interact(
            area,
            ui.scope_id().with("source"),
            if live { Sense::hover() } else { Sense::click() },
        );
        action
            .widget_info(|| WidgetInfo::labeled(Role::Button, !live, format!("解析ソース {name}")));
        if !live && (action.hovered() || action.has_focus()) {
            p.rect_filled(area, 7., FIELD);
        }
        let plate = Rect::from_center_size(pos2(x + 22., y), vec2(36., 36.));
        p.rect_filled(
            plate,
            8.,
            if live {
                Color::from_rgb(61, 40, 44)
            } else {
                Color::from_rgb(37, 45, 57)
            },
        );
        icon(
            p,
            plate.center(),
            symbol,
            20.,
            if live { RED } else { TEXT },
        );
        let start = x + 52.;
        let max = (area.right() - start - 24.).max(20.);
        let label = rect(start, y - 22., max, 23.);
        elide(p, label, &name, bold(16.), MAIN);
        if !live {
            let len = p.layout_no_wrap(name.clone(), bold(16.), MAIN).size().x;
            icon(
                p,
                pos2(start + len.min(max) + 13., y - 10.),
                Icon::ChevronDown,
                14.,
                TEXT,
            );
        }
        p.text(
            pos2(start, y + 11.),
            Align2::LEFT_CENTER,
            kind,
            number(11.5),
            if live { RED } else { MINT },
        );
        if let Some(data) = data {
            let f = data.reading().spectrum.format;
            let rate = f.rate() as f32 / 1000.;
            let meta = format!(
                "·   {rate} kHz   ·   {}",
                if f.stereo() { "Stereo" } else { "Mono" }
            );
            elide(
                p,
                rect(start + 42., y + 1., area.right() - start - 42., 20.),
                &meta,
                font(12.),
                MUTED,
            );
        }
        if !live {
            if action.clicked() {
                self.dialog = Some(Dialog::Source);
            }
            action
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("デモの切替 • 入力チャンネルの選択");
        }
    }

    fn tabs(&mut self, ui: &Ui, r: Rect) {
        let p = ui.painter();
        let narrow = r.width() < 728.;
        let compact = r.width() < 615.;
        let labels = if narrow {
            ["周波数", "時間・周波数", "ステレオ", "伝達関数", "音量"]
        } else {
            View::ALL.map(View::label)
        };
        let symbols = [
            Icon::ChartArea,
            Icon::ScanLine,
            Icon::Orbit,
            Icon::ChartSpline,
            Icon::AudioLines,
        ];
        let pad = if narrow { 13. } else { 18. };
        let text_widths = labels.map(|s| p.layout_no_wrap(s.into(), font(14.), MAIN).size().x);
        let used = text_widths.iter().sum::<f32>() + if compact { 0. } else { 5. * 24. };
        let gap = ((r.width() - 2. * pad - used) / 5.).clamp(5., 38.);
        let mut x = r.left() + pad;
        for (i, view) in View::ALL.iter().copied().enumerate() {
            let active = self.view == view;
            let width = text_widths[i] + if compact { 0. } else { 24. } + gap;
            let tab = rect(x, r.top(), width, r.height());
            let response = ui.interact(tab, ui.scope_id().with(("tab", i)), Sense::click());
            response.widget_info(|| WidgetInfo::selected(Role::Tab, true, active, view.label()));
            let color = if active {
                MINT
            } else if response.hovered() {
                MAIN
            } else {
                MUTED
            };
            let mut start = x + gap * 0.5;
            if !compact {
                icon(p, pos2(start + 8., r.center().y), symbols[i], 16., color);
                start += 24.;
            }
            p.text(
                pos2(start, r.center().y),
                Align2::LEFT_CENTER,
                labels[i],
                font(14.),
                color,
            );
            if active {
                p.rect_filled(
                    rect(x + gap * 0.3, r.bottom() - 2., width - gap * 0.6, 2.5),
                    1.,
                    MINT,
                );
            }
            if response.has_focus() {
                border(p, tab.shrink(3.), 6., MINT);
            }
            if response.clicked() {
                self.view = view;
            }
            response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{}  [{}]", view.label(), i + 1));
            x += width;
        }
    }

    fn tools(&mut self, ui: &Ui, r: Rect, data: &Data) {
        let p = ui.painter();
        let reading = data.reading();
        let y = r.center().y;
        let mut x = r.left() + 23.;
        let stereo = reading.spectrum.format.stereo();
        let keys = match self.view {
            View::Loudness => [("Momentary", MINT), ("Short-term", LILAC)],
            View::Stereo if stereo && self.chart.mid_side => [("Mid", MINT), ("Side", LILAC)],
            View::Transfer => [("H1   L → R", MINT), ("Coherence", AMBER)],
            View::Spectrogram => [
                (if stereo { "Peak · L / R" } else { "Mono" }, MINT),
                ("", LILAC),
            ],
            _ => [
                (if stereo { "L" } else { "Mono" }, MINT),
                (if stereo { "R" } else { "" }, LILAC),
            ],
        };
        for (i, (label, color)) in keys.into_iter().enumerate() {
            if label.is_empty() {
                continue;
            }
            let toggle = stereo && self.view == View::Spectrum;
            let on = !toggle || self.chart.show[i];
            let ink = if on { color } else { MUTED };
            let w = p.layout_no_wrap(label.into(), font(13.), ink).size().x;
            p.rect_filled(rect(x, y - 1.5, 15., 3.), 2., ink);
            p.text(
                pos2(x + 21., y),
                Align2::LEFT_CENTER,
                label,
                font(13.),
                if on { TEXT } else { MUTED },
            );
            if toggle {
                let response = ui.interact(
                    rect(x - 5., y - 14., w + 32., 28.),
                    ui.scope_id().with(("trace", i)),
                    Sense::click(),
                );
                response.widget_info(|| {
                    WidgetInfo::selected(Role::CheckBox, true, on, format!("表示 {label}"))
                });
                if response.clicked() {
                    self.chart.show[i] = !on;
                    if self.chart.show == [false, false] {
                        self.chart.show[1 - i] = true;
                    }
                }
                if response.has_focus() {
                    border(p, response.rect, 4., MINT);
                }
                response
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(format!("{label} の表示切替"));
            }
            x += w + 42.;
        }
        let fft = reading.spectrum.size.get();
        let compact = r.width() < 690.;
        let mut right = r.right() - 18.;
        let width = if compact { 111. } else { 126. };
        right -= width;
        let label = format!("FFT {fft}");
        if Button::new(&label)
            .icon(Icon::SlidersHorizontal)
            .tip("FFT サイズ・グラフ設定")
            .tone(Tone::Field)
            .show(ui, rect(right, y - 14., width, 28.), "settings")
            .clicked()
        {
            self.dialog = Some(Dialog::Settings);
        }
        if self.view == View::Spectrum {
            let has = self.baseline.as_ref().is_some_and(|b| b.visible);
            right -= if compact { 44. } else { 123. };
            let label = if self.baseline.is_some() {
                "比較基準"
            } else {
                "基準を固定"
            };
            if Button::new(label)
                .icon(if has {
                    Icon::BookmarkCheck
                } else {
                    Icon::Bookmark
                })
                .compact(compact)
                .tone(if has { Tone::Active } else { Tone::Bare })
                .tip("比較基準を管理  B")
                .show(
                    ui,
                    rect(right, y - 14., if compact { 36. } else { 112. }, 28.),
                    "baseline",
                )
                .clicked()
            {
                self.dialog = Some(Dialog::Baseline);
            }
            if let Some(b) = &self.baseline
                && b.visible
                && right - x > 72.
            {
                p.rect_filled(rect(x, y - 1.5, 14., 3.), 1., AMBER);
                elide(
                    p,
                    rect(x + 22., y - 12., right - x - 32., 24.),
                    &b.name,
                    font(12.),
                    AMBER,
                );
            }
        }
        if self.nav.freq.span < 0.999
            && matches!(
                self.view,
                View::Spectrum | View::Transfer | View::Spectrogram
            )
            && Button::new("ズーム解除")
                .icon(Icon::RotateCcw)
                .compact(true)
                .show(ui, rect(right - 42., y - 14., 32., 28.), "reset-f")
                .clicked()
        {
            self.nav.freq = Default::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workspace_bounds_fit() {
        for (w, h) in [(780., 560.), (1024., 700.), (1260., 820.), (1920., 1080.)] {
            let r = rect(0., 0., w, h);
            let layout = Layout::fit(r);
            assert!(layout.chart.width() > 520. && layout.chart.height() > 270.);
            assert!(r.contains_rect(layout.timeline));
            assert_eq!(layout.side.bottom(), layout.timeline.top());
            assert_eq!(layout.timeline.bottom(), r.bottom());
        }
    }
}
